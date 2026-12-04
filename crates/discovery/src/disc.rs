use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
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
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

fn is_link_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

fn is_lan(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback() || is_link_local(ip) || is_private(ip)
}

const SPECIAL_V4: [(Ipv4Addr, u32); 14] = [
    (Ipv4Addr::UNSPECIFIED, 8),
    (Ipv4Addr::new(192, 0, 0, 0), 29),
    (Ipv4Addr::new(192, 0, 0, 9), 32),
    (Ipv4Addr::new(192, 0, 0, 170), 32),
    (Ipv4Addr::new(192, 0, 0, 171), 32),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(192, 31, 196, 0), 24),
    (Ipv4Addr::new(192, 52, 193, 0), 24),
    (Ipv4Addr::new(192, 88, 99, 0), 24),
    (Ipv4Addr::new(192, 175, 48, 0), 24),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::BROADCAST, 32),
];

const SPECIAL_V6: [(Ipv6Addr, u32); 11] = [
    (Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0), 64),
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 1, 0, 0, 0, 0, 0, 1), 128),
    (Ipv6Addr::new(0x2001, 2, 0, 0, 0, 0, 0, 0), 48),
    (Ipv6Addr::new(0x2001, 3, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 4, 0x112, 0, 0, 0, 0, 0), 48),
    (Ipv6Addr::new(0x2001, 5, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 0x10, 0, 0, 0, 0, 0, 0), 28),
    (Ipv6Addr::new(0x2001, 0x20, 0, 0, 0, 0, 0, 0), 28),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
];

fn is_special(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            ip.is_multicast()
                || SPECIAL_V4
                    .iter()
                    .any(|(net, bits)| u32::from(ip) >> (32 - bits) == u32::from(*net) >> (32 - bits))
        }
        IpAddr::V6(ip) => {
            ip.is_multicast()
                || SPECIAL_V6
                    .iter()
                    .any(|(net, bits)| u128::from(ip) >> (128 - bits) == u128::from(*net) >> (128 - bits))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Scope {
    Wan,
    Lan,
    Loopback,
}

impl Scope {
    fn of(ip: IpAddr) -> Self {
        let ip = ip.to_canonical();
        if ip.is_loopback() {
            Self::Loopback
        } else if is_lan(ip) {
            Self::Lan
        } else {
            Self::Wan
        }
    }
}

fn relayable(sender: Scope, ip: IpAddr, udp_port: u16) -> bool {
    let ip = ip.to_canonical();
    udp_port > MIN_DISCOVERY_UDP_PORT
        && !ip.is_unspecified()
        && !is_special(ip)
        && (!ip.is_loopback() || sender == Scope::Loopback)
        && (!is_lan(ip) || sender >= Scope::Lan)
}

fn locality(ip: IpAddr) -> u8 {
    if ip.is_unspecified() {
        0
    } else if ip.is_loopback() {
        1
    } else if is_link_local(ip) {
        2
    } else if is_private(ip) {
        3
    } else {
        4
    }
}

fn endpoint(enr: &Enr) -> Option<(IpAddr, Option<u16>)> {
    let v4 = enr
        .ip4()
        .filter(|ip| !ip.is_multicast())
        .map(|ip| (IpAddr::V4(ip), enr.udp4()));
    let v6 = enr
        .ip6()
        .filter(|ip| !ip.is_multicast())
        .map(|ip| match ip.to_ipv4_mapped() {
            Some(mapped) => (IpAddr::V4(mapped), enr.udp4()),
            None => (IpAddr::V6(ip), enr.udp6().or(enr.udp4())),
        });
    match (v4, v6) {
        (Some(v4), Some(v6)) => Some(if locality(v4.0) >= locality(v6.0) { v4 } else { v6 }),
        (v4, v6) => v4.or(v6),
    }
}

fn keep_enr(enr: &Enr, local: NodeId) -> bool {
    let Some((ip, _)) = endpoint(enr) else {
        return false;
    };
    enr.node_id() != local && enr.tcp4().is_some() && !is_private(ip)
}

fn relayed_enr(sender: Scope, enr: &Enr) -> bool {
    endpoint(enr).is_some_and(|(ip, udp)| relayable(sender, ip, udp.unwrap_or(0)))
}

fn v5_scope(boot: &[Enr]) -> Scope {
    boot.iter()
        .filter_map(|b| endpoint(b).map(|(ip, _)| Scope::of(ip)))
        .max()
        .unwrap_or(Scope::Wan)
}

fn v4_scope(boot: &[NodeRecord]) -> Scope {
    boot.iter()
        .map(|b| Scope::of(b.address))
        .max()
        .unwrap_or(Scope::Wan)
}

fn keep_record(record: &NodeRecord, local: &NodeRecord) -> bool {
    record.id != local.id && record.tcp_port != 0 && id2pk(record.id).is_ok()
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

#[derive(Default)]
struct V5Boot {
    configured: Vec<Enr>,
    coordinator: Vec<Enr>,
}

impl V5Boot {
    fn all(&self) -> Vec<Enr> {
        self.configured.iter().chain(&self.coordinator).cloned().collect()
    }
}

pub(crate) struct DiscV5 {
    boot: Arc<Mutex<V5Boot>>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl DiscV5 {
    pub(crate) fn new() -> Self {
        Self {
            boot: Arc::default(),
            task: Mutex::new(None),
        }
    }

    pub(crate) fn update_boot_nodes(&self, records: &[String]) -> Result<()> {
        let parsed = parse_v5_boot(records)?;
        self.boot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .configured = parsed;
        Ok(())
    }

    pub(crate) fn update_coordinator_records(&self, records: &[String]) -> Result<()> {
        let parsed = parse_v5_boot(records)?;
        self.boot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .coordinator = parsed;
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
                let boot = boot.lock().unwrap_or_else(PoisonError::into_inner).all();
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
    let scope = v5_scope(&boot);
    let table_filter: fn(&Enr) -> bool = match scope {
        Scope::Wan => |enr| relayed_enr(Scope::Wan, enr),
        Scope::Lan => |enr| relayed_enr(Scope::Lan, enr),
        Scope::Loopback => |enr| relayed_enr(Scope::Loopback, enr),
    };
    let config = ConfigBuilder::new(ListenConfig::from_ip(Ipv4Addr::UNSPECIFIED.into(), 0))
        .table_filter(table_filter)
        .build();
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
                    if keep_enr(&enr, local)
                        && relayed_enr(scope, &enr)
                        && tx.send((enr.to_base64(), SOURCE_V5)).await.is_err()
                    {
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
                    if keep_enr(&enr, local) && relayed_enr(scope, &enr) && tx.send((enr.to_base64(), SOURCE_V5)).await.is_err() {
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
    let scope = v4_scope(&boot);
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
                    for record in found_v4(update, scope, &local) {
                        if tx.send((record.to_string(), SOURCE_V4)).await.is_err() {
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
                if relayable(Scope::of(src.ip()), record.address, record.udp_port)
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

// reth's `DiscoveryUpdate` does not say which peer relayed a record, so its records are checked as if
// relayed from the network the boot nodes are on, as discv5's `Discovered` events are.
fn found_v4(update: DiscoveryUpdate, scope: Scope, local: &NodeRecord) -> Vec<NodeRecord> {
    flatten(update)
        .into_iter()
        .filter(|r| relayable(scope, r.address, r.udp_port) && keep_record(r, local))
        .collect()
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

    #[test]
    fn relayed_addresses_follow_devp2p_relay_rules() {
        let addrs = [
            "0.0.0.0",
            "0.1.2.3",
            "::",
            "127.0.0.2",
            "::1",
            "10.1.2.3",
            "172.16.5.4",
            "192.168.1.1",
            "169.254.1.2",
            "fe80::1",
            "fc00::1",
            "198.51.100.7",
            "192.0.2.1",
            "203.0.113.5",
            "198.19.0.1",
            "192.0.0.9",
            "192.0.0.8",
            "192.0.0.10",
            "224.0.0.7",
            "ff02::1",
            "255.255.255.255",
            "2001:db8::1",
            "2002::1",
            "2001:4:112::1",
            "2001:1::1",
            "2001:1::2",
            "240.0.0.7",
            "8.8.8.8",
            "100.64.0.1",
            "2a01::1",
            "::ffff:10.1.2.3",
            "::ffff:8.8.8.8",
            "::ffff:198.51.100.7",
        ];
        let (t, f) = (true, false);
        let expected = [
            (
                "127.0.0.1",
                [
                    f, f, f, t, t, t, t, t, t, t, t, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    t, t, f,
                ],
            ),
            (
                "169.254.0.1",
                [
                    f, f, f, f, f, t, t, t, t, t, t, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    t, t, f,
                ],
            ),
            (
                "10.0.0.1",
                [
                    f, f, f, f, f, t, t, t, t, t, t, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    t, t, f,
                ],
            ),
            (
                "8.8.4.4",
                [
                    f, f, f, f, f, f, f, f, f, f, f, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    f, t, f,
                ],
            ),
        ];
        for (sender, want) in expected {
            let scope = Scope::of(sender.parse().unwrap());
            let got: Vec<bool> = addrs
                .iter()
                .map(|a| relayable(scope, a.parse().unwrap(), 30303))
                .collect();
            assert_eq!(got, want, "relayed by {sender}");
        }
        let public = "8.8.8.8".parse().unwrap();
        assert!(!relayable(Scope::Wan, public, 1024));
        assert!(relayable(Scope::Wan, public, 1025));
    }

    #[test]
    fn v4_table_updates_from_public_boot_nodes_drop_local_and_special_addresses() {
        let key = "f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e8855863";
        let record = |addr: &str| NodeRecord::from_str(&format!("enode://{key}6b@{addr}")).unwrap();
        let mut local = record("1.2.3.4:30303");
        local.id = PeerId::random();
        let (wan, loopback) = (
            v4_scope(&[record("8.8.4.4:30303")]),
            v4_scope(&[record("127.77.0.1:30303")]),
        );
        assert_eq!((wan, loopback), (Scope::Wan, Scope::Loopback));
        let update = || {
            DiscoveryUpdate::Batch(vec![
                DiscoveryUpdate::Added(record("8.8.8.8:30303")),
                DiscoveryUpdate::Added(record("10.1.2.3:30303")),
                DiscoveryUpdate::DiscoveredAtCapacity(record("127.0.0.2:30303")),
                DiscoveryUpdate::Added(record("169.254.1.2:30303")),
                DiscoveryUpdate::Added(record("198.51.100.7:30303")),
                DiscoveryUpdate::DiscoveredAtCapacity(record("9.9.9.9:1000")),
                DiscoveryUpdate::Added(record("[::ffff:192.168.1.1]:30303")),
            ])
        };
        assert_eq!(found_v4(update(), wan, &local), vec![record("8.8.8.8:30303")]);
        assert_eq!(
            found_v4(update(), loopback, &local),
            vec![
                record("8.8.8.8:30303"),
                record("10.1.2.3:30303"),
                record("127.0.0.2:30303"),
                record("169.254.1.2:30303"),
                record("[::ffff:192.168.1.1]:30303"),
            ]
        );
    }

    #[test]
    fn v5_records_relayed_from_public_boot_nodes_drop_local_and_special_addresses() {
        let key = CombinedKey::generate_secp256k1();
        let record =
            |ip: Ipv4Addr, udp: u16| Enr::builder().ip4(ip).udp4(udp).tcp4(30303).build(&key).unwrap();
        let public_boot = [record(Ipv4Addr::new(8, 8, 4, 4), 30303)];
        let loopback_boot = [record(Ipv4Addr::new(127, 77, 0, 1), 30303)];
        let (wan, loopback) = (v5_scope(&public_boot), v5_scope(&loopback_boot));
        assert_eq!((wan, loopback), (Scope::Wan, Scope::Loopback));
        assert!(relayed_enr(wan, &record(Ipv4Addr::new(240, 0, 0, 7), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(127, 0, 0, 2), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(169, 254, 1, 2), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(198, 51, 100, 7), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(240, 0, 0, 7), 1000)));
        assert!(relayed_enr(loopback, &record(Ipv4Addr::new(127, 0, 0, 2), 30303)));
        assert!(!relayed_enr(
            loopback,
            &record(Ipv4Addr::new(198, 51, 100, 7), 30303)
        ));
    }
}
