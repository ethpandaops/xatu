use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    str::FromStr,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Result, anyhow};
use discv5::{ConfigBuilder, Discv5, Enr, Event, ListenConfig};
use enr::{CombinedKey, NodeId};
use reth_discv4::{
    DiscoveryUpdate, Discv4, Discv4Config, IngressHandler, NodeRecord,
    proto::{Message, MessageId},
};
use reth_network_peers::{AnyNode, PeerId, id2pk};
use tokio::{net::UdpSocket, sync::mpsc, task::JoinHandle, time::sleep};
use tokio_util::sync::CancellationToken;

pub(crate) const SOURCE_V4: &str = "discV4";
pub(crate) const SOURCE_V5: &str = "discV5";

pub(crate) type Found = (String, &'static str);

const MIN_LOOKUP_INTERVAL: Duration = Duration::from_secs(1);
// reth evicts unanswered `FindNode`s only every `request_timeout` (20 s by default); go-ethereum gives up on
// a reply after 500 ms.
const V4_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

fn lookup_ticker() -> tokio::time::Interval {
    let mut tick = tokio::time::interval(MIN_LOOKUP_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick
}

fn is_private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

fn keep_enr(enr: &Enr, local: NodeId) -> bool {
    let Some(ip) = enr.ip4().map(IpAddr::V4).or_else(|| enr.ip6().map(IpAddr::V6)) else {
        return false;
    };
    enr.node_id() != local && enr.tcp4().is_some() && !is_private(ip)
}

fn keep_record(record: &NodeRecord, local: &NodeRecord) -> bool {
    record.id != local.id && record.tcp_port != 0 && !is_private(record.address) && id2pk(record.id).is_ok()
}

pub(crate) fn parse_v5_boot(records: &[String]) -> Result<Vec<Enr>> {
    records
        .iter()
        .filter(|r| r.starts_with("enr:"))
        .map(|r| Enr::from_str(r).map_err(|e| anyhow!("invalid boot node {r}: {e}")))
        .collect()
}

pub(crate) fn parse_v4_boot(records: &[String]) -> Result<Vec<NodeRecord>> {
    records
        .iter()
        .map(|r| {
            let node = AnyNode::from_str(r).map_err(|e| anyhow!("invalid boot node {r}: {e}"))?;
            match node {
                AnyNode::NodeRecord(n) => Ok(n),
                AnyNode::Enr(enr) => {
                    NodeRecord::try_from(&enr).map_err(|e| anyhow!("invalid boot node {r}: {e}"))
                }
                _ => Err(anyhow!("invalid boot node {r}: missing endpoint")),
            }
        })
        .collect()
}

pub(crate) struct DiscV5 {
    boot: Arc<Mutex<Vec<Enr>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl DiscV5 {
    pub(crate) fn new() -> Self {
        Self {
            boot: Arc::new(Mutex::new(Vec::new())),
            task: Mutex::new(None),
        }
    }

    pub(crate) fn update_boot_nodes(&self, records: &[String]) -> Result<()> {
        let parsed = parse_v5_boot(records)?;
        *self.boot.lock().unwrap_or_else(PoisonError::into_inner) = parsed;
        Ok(())
    }

    pub(crate) async fn stop(&self) {
        let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut task) = task
            && tokio::time::timeout(STOP_TIMEOUT, &mut task).await.is_err()
        {
            task.abort();
        }
    }

    pub(crate) fn start(&self, restart: Duration, tx: mpsc::Sender<Found>, cancel: CancellationToken) {
        let mut task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
        if task.is_some() {
            return;
        }
        let boot = self.boot.clone();
        *task = Some(tokio::spawn(async move {
            loop {
                let boot = boot.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let round = cancel.child_token();
                let res = run_v5(boot, tx.clone(), round.clone(), restart).await;
                round.cancel();
                if let Err(e) = res {
                    tracing::error!(error = %e, module = crate::MODULE_DISC, "Failed to restart new node discovery");
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        () = sleep(restart) => {}
                    }
                }
                if cancel.is_cancelled() {
                    return;
                }
            }
        }));
    }
}

async fn run_v5(
    boot: Vec<Enr>,
    tx: mpsc::Sender<Found>,
    cancel: CancellationToken,
    restart: Duration,
) -> Result<()> {
    let key = CombinedKey::generate_secp256k1();
    let enr = Enr::builder()
        .ip4(Ipv4Addr::UNSPECIFIED)
        .tcp4(0)
        .build(&key)
        .map_err(|e| anyhow!("building local enr: {e}"))?;
    let local = enr.node_id();
    let config = ConfigBuilder::new(ListenConfig::from_ip(Ipv4Addr::UNSPECIFIED.into(), 0)).build();
    let mut disc = Discv5::new(enr, key, config).map_err(|e| anyhow!(e))?;
    disc.start().await.map_err(|e| anyhow!("{e:?}"))?;
    tracing::info!(ENR = %disc.local_enr().to_base64(), module = crate::MODULE_DISC, "Started discovery v5");
    for b in boot {
        if keep_enr(&b, local) && tx.send((b.to_base64(), SOURCE_V5)).await.is_err() {
            return Ok(());
        }
        if let Err(e) = disc.add_enr(b) {
            tracing::debug!(error = e, "failed to add boot node");
        }
    }
    let mut events = disc.event_stream().await.map_err(|e| anyhow!("{e:?}"))?;
    let disc = Arc::new(disc);

    let lookups = {
        let disc = disc.clone();
        let tx = tx.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move {
            let mut tick = lookup_ticker();
            while !cancel.is_cancelled() {
                tick.tick().await;
                for enr in disc.find_node(NodeId::random()).await.unwrap_or_default() {
                    if keep_enr(&enr, local) && tx.send((enr.to_base64(), SOURCE_V5)).await.is_err() {
                        return;
                    }
                }
            }
        })
    };

    let deadline = sleep(restart);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            () = &mut deadline => break,
            ev = events.recv() => match ev {
                Some(Event::Discovered(enr)) => {
                    if keep_enr(&enr, local) && tx.send((enr.to_base64(), SOURCE_V5)).await.is_err() {
                        break;
                    }
                }
                Some(_) => {}
                None => break,
            },
        }
    }
    cancel.cancel();
    lookups.abort();
    let _ = lookups.await;
    if let Ok(mut disc) = Arc::try_unwrap(disc) {
        disc.shutdown();
    }
    Ok(())
}

pub(crate) struct DiscV4 {
    boot: Arc<Mutex<Vec<NodeRecord>>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl DiscV4 {
    pub(crate) fn new() -> Self {
        Self {
            boot: Arc::new(Mutex::new(Vec::new())),
            task: Mutex::new(None),
        }
    }

    pub(crate) fn update_boot_nodes(&self, records: &[String]) -> Result<()> {
        let parsed = parse_v4_boot(records)?;
        *self.boot.lock().unwrap_or_else(PoisonError::into_inner) = parsed;
        Ok(())
    }

    pub(crate) async fn stop(&self) {
        let task = self.task.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(mut task) = task
            && tokio::time::timeout(STOP_TIMEOUT, &mut task).await.is_err()
        {
            task.abort();
        }
    }

    pub(crate) fn start(&self, restart: Duration, tx: mpsc::Sender<Found>, cancel: CancellationToken) {
        let mut task = self.task.lock().unwrap_or_else(PoisonError::into_inner);
        if task.is_some() {
            return;
        }
        let boot = self.boot.clone();
        *task = Some(tokio::spawn(async move {
            loop {
                let boot = boot.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let round = cancel.child_token();
                let res = run_v4(boot, tx.clone(), round.clone(), restart).await;
                round.cancel();
                if let Err(e) = res {
                    tracing::error!(error = %e, module = crate::MODULE_DISC, "Failed to restart new node discovery");
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        () = sleep(restart) => {}
                    }
                }
                if cancel.is_cancelled() {
                    return;
                }
            }
        }));
    }
}

async fn run_v4(
    boot: Vec<NodeRecord>,
    tx: mpsc::Sender<Found>,
    cancel: CancellationToken,
    restart: Duration,
) -> Result<()> {
    let secret = secp256k1::SecretKey::new(&mut rand::rng());
    let socket = Arc::new(UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0))).await?);
    let local = NodeRecord::from_secret_key(socket.local_addr()?, &secret);
    let config = Discv4Config::builder()
        .add_boot_nodes(boot)
        .external_ip_resolver(None)
        .request_timeout(V4_REQUEST_TIMEOUT)
        .lookup_neighbours_expiration(V4_REQUEST_TIMEOUT)
        .build();
    let (disc, mut service, ingress) = Discv4::bind_shared(socket.clone(), None, local, secret, config)?;
    let local = disc.node_record();
    let mut updates = service.update_stream();
    let service = service.spawn();
    let enr = CombinedKey::secp256k1_from_bytes(&mut secret.to_secret_bytes())
        .ok()
        .and_then(|key| Enr::builder().udp4(local.udp_port).tcp4(0).build(&key).ok())
        .map_or_else(String::new, |e| e.to_base64());
    tracing::info!(ENR = %enr, module = crate::MODULE_DISC, "Started discovery v4");
    let receiver = tokio::spawn(receive_v4(socket, ingress, tx.clone(), local));

    // A reth lookup only completes once every node it pinged answered or its
    // ping expired, so v4 lookups are started on the timer without waiting for
    // the previous one; results are taken from the `Neighbours` packets.
    let lookups = {
        let disc = disc.clone();
        tokio::spawn(async move {
            let mut tick = lookup_ticker();
            loop {
                tick.tick().await;
                disc.send_lookup(PeerId::random());
            }
        })
    };

    let deadline = sleep(restart);
    tokio::pin!(deadline);
    loop {
        tokio::select! {
            () = cancel.cancelled() => break,
            () = &mut deadline => break,
            update = futures::StreamExt::next(&mut updates) => match update {
                Some(update) => {
                    for record in flatten(update) {
                        if keep_record(&record, &local) && tx.send((record.to_string(), SOURCE_V4)).await.is_err() {
                            break;
                        }
                    }
                }
                None => break,
            },
        }
    }
    cancel.cancel();
    lookups.abort();
    receiver.abort();
    let _ = lookups.await;
    disc.terminate();
    service.abort();
    Ok(())
}

const NEIGHBOURS_PACKET_TYPE_OFFSET: usize = 97;
const MIN_DISCOVERY_UDP_PORT: u16 = 1024;

fn is_lan(ip: IpAddr) -> bool {
    ip.is_loopback() || is_private(ip)
}

fn relayable(sender: IpAddr, record: &NodeRecord) -> bool {
    let ip = record.address;
    record.udp_port > MIN_DISCOVERY_UDP_PORT
        && !ip.is_unspecified()
        && (!ip.is_loopback() || sender.is_loopback())
        && (!is_lan(ip) || is_lan(sender))
}

async fn receive_v4(
    socket: Arc<UdpSocket>,
    mut ingress: IngressHandler,
    tx: mpsc::Sender<Found>,
    local: NodeRecord,
) {
    let mut buf = vec![0u8; 1280];
    loop {
        let (n, src) = match socket.recv_from(&mut buf).await {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!(error = %e, "discv4 receive failed");
                continue;
            }
        };
        let data = &buf[..n];
        if data.get(NEIGHBOURS_PACKET_TYPE_OFFSET) == Some(&(MessageId::Neighbours as u8))
            && let Ok(packet) = Message::decode(data)
            && let Message::Neighbours(neighbours) = packet.msg
        {
            for record in neighbours.nodes.into_iter().map(NodeRecord::into_ipv4_mapped) {
                if relayable(src.ip(), &record)
                    && keep_record(&record, &local)
                    && tx.send((record.to_string(), SOURCE_V4)).await.is_err()
                {
                    return;
                }
            }
        }
        ingress.handle_packet(data, src).await;
    }
}

fn flatten(update: DiscoveryUpdate) -> Vec<NodeRecord> {
    match update {
        DiscoveryUpdate::Added(r) | DiscoveryUpdate::DiscoveredAtCapacity(r) => vec![r],
        DiscoveryUpdate::Batch(batch) => batch.into_iter().flat_map(flatten).collect(),
        DiscoveryUpdate::EnrForkId(..) | DiscoveryUpdate::Removed(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENR: &str = "enr:-Ju4QMLAw-zYfRQe4g0Zm1meVnifDXm8pSF5_YPPJeg1T-CpHtILwIKcSiRp8z-2227SV9Hwh0Y3YbhEmv7IfHoAlVkBg2V0aMvKhMN2z4uEaTCwV4JpZIJ2NIJpcIR_TQABiXNlY3AyNTZrMaEDzhNegyc_-MJ3hR1OgyB24XPbiBv7JAM2xWf3-80ju72DdGNwgnZfg3VkcIJ2Xw";

    #[test]
    fn enr_strings_round_trip() {
        let enr = Enr::from_str(ENR).unwrap();
        assert_eq!(enr.to_base64(), ENR);
        assert!(keep_enr(&enr, NodeId::random()));
    }

    #[test]
    fn v4_boot_nodes_accept_enr_and_enode() {
        let parsed = parse_v4_boot(&[ENR.to_string()]).unwrap();
        assert_eq!(parsed[0].address, IpAddr::V4(Ipv4Addr::new(127, 77, 0, 1)));
        assert_eq!(parsed[0].udp_port, 30303);
        let enode = parsed[0].to_string();
        assert!(enode.starts_with("enode://") && enode.ends_with("@127.77.0.1:30303"));
        assert_eq!(parse_v4_boot(&[enode]).unwrap(), parsed);
    }

    #[test]
    fn v4_records_with_a_public_key_off_the_curve_are_dropped() {
        let key = "f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e8855863";
        let valid = NodeRecord::from_str(&format!("enode://{key}6b@1.2.3.4:30303")).unwrap();
        let off_curve = NodeRecord::from_str(&format!("enode://{key}6c@1.2.3.5:30303")).unwrap();
        let mut local = valid;
        local.id = PeerId::random();
        assert!(keep_record(&valid, &local));
        assert!(!keep_record(&off_curve, &local));
    }
}
