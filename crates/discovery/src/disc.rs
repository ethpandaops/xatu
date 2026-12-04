use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::{Result, anyhow};
use discv5::{ConfigBuilder, Discv5, Enr, Event, ListenConfig};
use enr::{CombinedKey, NodeId};
use reth_discv4::{
    Discv4, Discv4Config, IngressHandler, NodeRecord,
    proto::{Message, MessageId},
};
use reth_network_peers::PeerId;
use tokio::{net::UdpSocket, sync::mpsc, task::JoinHandle, time::sleep};
use tokio_util::sync::CancellationToken;

use crate::records::{
    Scope, found_v4, keep_enr, keep_record, parse_v4_boot, parse_v5_boot, relayable, relayed_enr, v4_scope,
    v5_scope,
};

pub(crate) const SOURCE_V4: &str = "discV4";
pub(crate) const SOURCE_V5: &str = "discV5";

pub(crate) type Found = (String, &'static str);

const MIN_LOOKUP_INTERVAL: Duration = Duration::from_secs(1);
// reth evicts unanswered `FindNode`s only every `request_timeout`, 20 s by default.
const V4_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

fn lookup_ticker() -> tokio::time::Interval {
    let mut tick = tokio::time::interval(MIN_LOOKUP_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick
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
