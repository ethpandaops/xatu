use std::{
    collections::HashMap,
    str::FromStr,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, Instant},
};

use alloy_rlp::Bytes;
use anyhow::{Result, anyhow, bail};
use discv5::Enr;
use enr::EnrPublicKey;
use futures::StreamExt;
use libp2p::{
    Multiaddr, PeerId, StreamProtocol, Swarm, SwarmBuilder, identify, identity, noise,
    request_response::{self, OutboundRequestId, ProtocolSupport},
    swarm::{ConnectionId, NetworkBehaviour, SwarmEvent, dial_opts::DialOpts},
    tcp, yamux,
};
use tokio::{
    sync::{Semaphore, mpsc, oneshot},
    time::{sleep, timeout},
};
use tokio_util::sync::CancellationToken;
use xatu_proto::xatu::ConsensusNodeStatus;

use crate::{
    beacon::{Beacon, ChainStatus},
    config::{ConsensusConfig, EthereumConfig},
    metrics::CRAWLER,
    rpc::{GOODBYE_V1, METADATA_V2, METADATA_V3, PING_V1, STATUS_V1, STATUS_V2, SszSnappy},
};

const IDENTIFY_TIMEOUT: Duration = Duration::from_secs(15);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const GOODBYE_TIMEOUT: Duration = Duration::from_secs(5);
const GOODBYE_CLIENT_SHUTDOWN: u64 = 1;
const UNKNOWN: &str = "unknown";
const MODULE: &str = "consensus_crawler";
const ERR_TOO_SOON: &str = "too soon";
const ERR_IDENTIFY_TIMEOUT: &str = "identify protocol timeout";
const ERR_REQUEST_STATUS: &str = "failed to request status";
const ERR_REQUEST_METADATA: &str = "failed to request metadata";
const REQ_CREATE_STREAM: &str = "failed to create stream";
const REQ_READ_RESPONSE: &str = "failed to read response";
const REQ_INVALID_RESPONSE: &str = "received invalid response";
const REQ_DECODE_RESPONSE: &str = "failed to decode response";

pub(crate) enum CrawlOutcome {
    Success(Box<ConsensusNodeStatus>),
}

#[derive(NetworkBehaviour)]
struct Behaviour {
    identify: identify::Behaviour,
    status: request_response::Behaviour<SszSnappy>,
    metadata: request_response::Behaviour<SszSnappy>,
    ping: request_response::Behaviour<SszSnappy>,
    goodbye: request_response::Behaviour<SszSnappy>,
}

#[derive(Clone, Copy)]
enum Rpc {
    Status,
    Metadata,
    Goodbye,
}

type Reply<T> = oneshot::Sender<std::result::Result<T, String>>;
type RequestReply = oneshot::Sender<std::result::Result<(StreamProtocol, Vec<u8>), &'static str>>;

#[derive(Clone)]
struct Identity {
    agent: String,
    protocols: Vec<StreamProtocol>,
}

impl Identity {
    fn unknown() -> Self {
        Self {
            agent: UNKNOWN.to_string(),
            protocols: Vec::new(),
        }
    }

    fn pick(&self, preferred: &'static str, fallback: &'static str) -> &'static str {
        if self.protocols.iter().any(|p| p.as_ref() == preferred) {
            preferred
        } else {
            fallback
        }
    }
}

fn request_error_type(e: &request_response::OutboundFailure) -> &'static str {
    match e {
        request_response::OutboundFailure::Io(e) if e.to_string().starts_with("error response") => {
            REQ_INVALID_RESPONSE
        }
        request_response::OutboundFailure::Io(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            REQ_DECODE_RESPONSE
        }
        request_response::OutboundFailure::Io(_) | request_response::OutboundFailure::Timeout => {
            REQ_READ_RESPONSE
        }
        _ => REQ_CREATE_STREAM,
    }
}

enum Command {
    Dial(PeerId, Multiaddr, Reply<()>),
    Identify(PeerId, oneshot::Sender<Identity>),
    Request(PeerId, Rpc, Vec<u8>, RequestReply),
    Disconnect(PeerId),
}

pub(crate) struct Crawler {
    cmd: mpsc::UnboundedSender<Command>,
    beacon: Arc<Beacon>,
    config: ConsensusConfig,
    dial_slots: Arc<Semaphore>,
    queued: AtomicI64,
    cooloff: Mutex<HashMap<PeerId, Instant>>,
    pending: Mutex<HashMap<String, oneshot::Sender<CrawlOutcome>>>,
}

fn rpc_behaviour(protocols: &[&'static str]) -> request_response::Behaviour<SszSnappy> {
    request_response::Behaviour::new(
        protocols
            .iter()
            .map(|p| (StreamProtocol::new(p), ProtocolSupport::Full)),
        request_response::Config::default().with_request_timeout(REQUEST_TIMEOUT),
    )
}

impl Crawler {
    pub(crate) async fn new(
        eth: &EthereumConfig,
        config: &ConsensusConfig,
        cancel: CancellationToken,
    ) -> Result<Arc<Self>> {
        let beacon = Arc::new(Beacon::connect(eth).await?);
        let user_agent = xatu_common::version::full();
        let swarm = SwarmBuilder::with_existing_identity(identity::Keypair::generate_secp256k1())
            .with_tokio()
            .with_tcp(
                tcp::Config::default().nodelay(true),
                noise::Config::new,
                yamux::Config::default,
            )?
            .with_behaviour(|key| Behaviour {
                identify: identify::Behaviour::new(
                    identify::Config::new("eth2/1.0.0".to_string(), key.public())
                        .with_agent_version(user_agent),
                ),
                status: rpc_behaviour(&[STATUS_V2, STATUS_V1]),
                metadata: rpc_behaviour(&[METADATA_V3, METADATA_V2]),
                ping: rpc_behaviour(&[PING_V1]),
                goodbye: rpc_behaviour(&[GOODBYE_V1]),
            })?
            .with_swarm_config(|c| c.with_idle_connection_timeout(Duration::from_secs(10)))
            .build();
        let (cmd, rx) = mpsc::unbounded_channel();
        tokio::spawn(drive(swarm, rx, beacon.clone(), cancel.clone()));
        {
            let beacon = beacon.clone();
            let cancel = cancel.clone();
            let every = Duration::from_secs(beacon.chain.seconds_per_slot.max(1));
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = sleep(every) => {}
                    }
                    if let Err(e) = beacon.refresh().await {
                        tracing::error!(error = %e, "Failed to fetch and set status");
                    }
                }
            });
        }
        tracing::info!(module = MODULE, "Consensus crawler ready");
        Ok(Arc::new(Self {
            cmd,
            beacon,
            config: config.clone(),
            dial_slots: Arc::new(Semaphore::new(
                usize::try_from(config.dial_concurrency).unwrap_or(1).max(1),
            )),
            queued: AtomicI64::new(0),
            cooloff: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
        }))
    }

    pub(crate) fn crawl(self: &Arc<Self>, record: &str) -> Result<oneshot::Receiver<CrawlOutcome>> {
        let enr = Enr::from_str(record).map_err(|e| anyhow!("failed to parse node record: {e}"))?;
        let target = Target::from_enr(&enr)?;
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(record.to_string(), tx);
        let this = self.clone();
        let record = record.to_string();
        tokio::spawn(async move { this.run(record, enr, target).await });
        Ok(rx)
    }

    pub(crate) fn forget(&self, record: &str) {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(record);
    }

    fn on_our_network(&self, enr: &Enr) -> Result<(), String> {
        let ours = self.beacon.status().fork_digest;
        let theirs = enr
            .get_decodable::<Bytes>("eth2")
            .and_then(Result::ok)
            .filter(|b| b.len() == 16)
            .ok_or_else(|| "failed to load enr fork entry".to_string())?;
        if theirs[..4] != ours {
            return Err(format!(
                "fork digest mismatch: theirs 0x{} != ours 0x{}",
                hex::encode(&theirs[..4]),
                hex::encode(ours)
            ));
        }
        Ok(())
    }

    fn fail(target: &Target, reason: &str) {
        CRAWLER.failed.with_label_values(&[reason]).inc();
        tracing::error!(peer_id = %target.peer, error = %reason, module = MODULE, "Failed to crawl peer");
    }

    fn cooling_off(&self, peer: &PeerId) -> bool {
        self.cooloff
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(peer)
            .is_some_and(|at| at.elapsed() < self.config.cooloff_duration)
    }

    async fn run(self: Arc<Self>, record: String, enr: Enr, target: Target) {
        if let Err(e) = self.on_our_network(&enr) {
            tracing::debug!(enr = %record, error = %e, "Crawler: Node is not on our network, skipping");
            return;
        }
        let max_retries = u32::try_from(self.config.retry_attempts).unwrap_or(0);
        let mut attempts = 0u32;
        loop {
            CRAWLER
                .pending_dials
                .set(self.queued.fetch_add(1, Ordering::Relaxed) as f64);
            let permit = self.dial_slots.clone().acquire_owned().await.ok();
            CRAWLER
                .pending_dials
                .set((self.queued.fetch_sub(1, Ordering::Relaxed) - 1) as f64);
            let Some(permit) = permit else {
                return;
            };
            CRAWLER.nodes_processed.inc();
            if self.cooling_off(&target.peer) {
                Self::fail(&target, ERR_TOO_SOON);
                return;
            }
            let connected = self.connect(&target).await;
            drop(permit);
            if let Err(e) = connected {
                tracing::trace!(peer = %target.peer, error = %e, "Failed to connect to peer");
                return;
            }
            match self.crawl_connected(&record, &enr, &target).await {
                Ok(status) => {
                    CRAWLER
                        .successful
                        .with_label_values(&[&client_from_string(&status.name)])
                        .inc();
                    let tx = self
                        .pending
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&record);
                    if let Some(tx) = tx {
                        let _ = tx.send(CrawlOutcome::Success(Box::new(status)));
                    }
                    self.goodbye(target.peer).await;
                    return;
                }
                Err(Failure { reason, retryable }) => {
                    let _ = self.cmd.send(Command::Disconnect(target.peer));
                    if !retryable || attempts >= max_retries {
                        Self::fail(&target, &reason);
                        return;
                    }
                    attempts += 1;
                    self.cooloff
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .remove(&target.peer);
                    sleep(self.config.retry_delay * attempts).await;
                }
            }
        }
    }

    async fn connect(&self, target: &Target) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.cmd
            .send(Command::Dial(target.peer, target.addr.clone(), tx))
            .map_err(|_| anyhow!("crawler stopped"))?;
        match timeout(self.config.dial_timeout, rx).await {
            Ok(Ok(Ok(()))) => Ok(()),
            Ok(Ok(Err(e))) => Err(anyhow!("failed to connect to peer: {e}")),
            Ok(Err(_)) => Err(anyhow!("crawler stopped")),
            Err(_) => Err(anyhow!("failed to connect to peer: timeout")),
        }
    }

    async fn request(
        &self,
        peer: PeerId,
        rpc: Rpc,
        payload: Vec<u8>,
    ) -> Result<(StreamProtocol, Vec<u8>), &'static str> {
        let (tx, rx) = oneshot::channel();
        self.cmd
            .send(Command::Request(peer, rpc, payload, tx))
            .map_err(|_| REQ_CREATE_STREAM)?;
        match timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(REQ_CREATE_STREAM),
            Err(_) => Err(REQ_READ_RESPONSE),
        }
    }

    async fn request_counted(
        &self,
        peer: PeerId,
        rpc: Rpc,
        protocol: &'static str,
        payload: Vec<u8>,
    ) -> Result<(StreamProtocol, Vec<u8>), ()> {
        self.request(peer, rpc, payload).await.map_err(|kind| {
            CRAWLER.failed_requests.with_label_values(&[protocol, kind]).inc();
        })
    }

    async fn crawl_connected(
        &self,
        record: &str,
        enr: &Enr,
        target: &Target,
    ) -> Result<ConsensusNodeStatus, Failure> {
        let (tx, rx) = oneshot::channel();
        let _ = self.cmd.send(Command::Identify(target.peer, tx));
        let identity = timeout(IDENTIFY_TIMEOUT, rx)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_else(Identity::unknown);
        if identity.agent == UNKNOWN {
            return Err(Failure::retry(ERR_IDENTIFY_TIMEOUT));
        }
        {
            let mut cooloff = self.cooloff.lock().unwrap_or_else(PoisonError::into_inner);
            cooloff.retain(|_, at| at.elapsed() < self.config.cooloff_duration);
            cooloff.insert(target.peer, Instant::now());
        }

        let ours = self.beacon.status();
        let (_, rsp) = self
            .request_counted(
                target.peer,
                Rpc::Status,
                identity.pick(STATUS_V2, STATUS_V1),
                ours.to_ssz(),
            )
            .await
            .map_err(|()| Failure::retry(ERR_REQUEST_STATUS))?;
        let theirs = ChainStatus::from_ssz(&rsp).ok_or_else(|| {
            CRAWLER
                .failed_requests
                .with_label_values(&[identity.pick(STATUS_V2, STATUS_V1), REQ_DECODE_RESPONSE])
                .inc();
            Failure::retry(ERR_REQUEST_STATUS)
        })?;
        if theirs.fork_digest != ours.fork_digest {
            return Err(Failure::fatal(format!(
                "wrong fork digest in status message: ours 0x{} != theirs 0x{}",
                hex::encode(ours.fork_digest),
                hex::encode(theirs.fork_digest)
            )));
        }
        self.request_counted(
            target.peer,
            Rpc::Metadata,
            identity.pick(METADATA_V3, METADATA_V2),
            Vec::new(),
        )
        .await
        .map_err(|()| Failure::retry(ERR_REQUEST_METADATA))?;

        let chain = &self.beacon.chain;
        Ok(ConsensusNodeStatus {
            node_record: record.to_string(),
            node_id: hex::encode(enr.node_id().raw()),
            peer_id: target.peer.to_string(),
            name: identity.agent,
            fork_digest: theirs.fork_digest.to_vec(),
            next_fork_digest: enr_bytes(enr, "nfd"),
            finalized_root: theirs.finalized_root.to_vec(),
            finalized_epoch: theirs.finalized_epoch.to_be_bytes().to_vec(),
            finalized_epoch_start_date_time: Some(chain.epoch_start(theirs.finalized_epoch).into()),
            head_root: theirs.head_root.to_vec(),
            head_slot: theirs.head_slot.to_be_bytes().to_vec(),
            head_slot_start_date_time: Some(chain.slot_start(theirs.head_slot).into()),
            cgc: enr_bytes(enr, "cgc"),
            network_id: chain.network_id,
        })
    }

    async fn goodbye(&self, peer: PeerId) {
        let _ = timeout(
            GOODBYE_TIMEOUT,
            self.request(peer, Rpc::Goodbye, GOODBYE_CLIENT_SHUTDOWN.to_le_bytes().to_vec()),
        )
        .await;
        let _ = self.cmd.send(Command::Disconnect(peer));
    }
}

fn enr_bytes(enr: &Enr, key: &str) -> Vec<u8> {
    enr.get_decodable::<Bytes>(key)
        .and_then(Result::ok)
        .map_or_else(Vec::new, |b| b.to_vec())
}

struct Failure {
    reason: String,
    retryable: bool,
}

impl Failure {
    fn retry(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            retryable: true,
        }
    }

    fn fatal(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            retryable: false,
        }
    }
}

struct Target {
    peer: PeerId,
    addr: Multiaddr,
}

impl Target {
    fn from_enr(enr: &Enr) -> Result<Self> {
        let key = identity::secp256k1::PublicKey::try_from_bytes(&enr.public_key().encode())
            .map_err(|e| anyhow!("invalid enr public key: {e}"))?;
        let peer = PeerId::from_public_key(&identity::PublicKey::from(key));
        let addr = if let (Some(ip), Some(tcp)) = (enr.ip4(), enr.tcp4()) {
            format!("/ip4/{ip}/tcp/{tcp}")
        } else if let (Some(ip), Some(tcp)) = (enr.ip6(), enr.tcp6().or_else(|| enr.tcp4())) {
            format!("/ip6/{ip}/tcp/{tcp}")
        } else {
            bail!("enr has no tcp endpoint");
        };
        Ok(Self {
            peer,
            addr: addr.parse()?,
        })
    }
}

#[derive(Default)]
struct State {
    dials: HashMap<PeerId, Vec<Reply<()>>>,
    agents: HashMap<PeerId, Identity>,
    identify_waiters: HashMap<PeerId, Vec<oneshot::Sender<Identity>>>,
    requests: HashMap<OutboundRequestId, RequestReply>,
    connections: HashMap<ConnectionId, &'static str>,
}

async fn drive(
    mut swarm: Swarm<Behaviour>,
    mut rx: mpsc::UnboundedReceiver<Command>,
    beacon: Arc<Beacon>,
    cancel: CancellationToken,
) {
    let mut st = State::default();
    loop {
        tokio::select! {
            () = cancel.cancelled() => return,
            cmd = rx.recv() => match cmd {
                Some(cmd) => on_command(&mut swarm, &mut st, cmd),
                None => return,
            },
            ev = swarm.select_next_some() => on_event(&mut swarm, &mut st, &beacon, ev),
        }
    }
}

fn on_command(swarm: &mut Swarm<Behaviour>, st: &mut State, cmd: Command) {
    match cmd {
        Command::Dial(peer, addr, reply) => {
            if swarm.is_connected(&peer) {
                let _ = reply.send(Err("already connected to peer".to_string()));
                return;
            }
            match swarm.dial(DialOpts::peer_id(peer).addresses(vec![addr]).build()) {
                Ok(()) => st.dials.entry(peer).or_default().push(reply),
                Err(e) => {
                    let _ = reply.send(Err(e.to_string()));
                }
            }
        }
        Command::Identify(peer, reply) => {
            if let Some(identity) = st.agents.get(&peer) {
                let _ = reply.send(identity.clone());
            } else {
                st.identify_waiters.entry(peer).or_default().push(reply);
            }
        }
        Command::Request(peer, rpc, payload, reply) => {
            let b = swarm.behaviour_mut();
            let id = match rpc {
                Rpc::Status => b.status.send_request(&peer, payload),
                Rpc::Metadata => b.metadata.send_request(&peer, payload),
                Rpc::Goodbye => b.goodbye.send_request(&peer, payload),
            };
            st.requests.insert(id, reply);
        }
        Command::Disconnect(peer) => {
            let _ = swarm.disconnect_peer_id(peer);
        }
    }
}

fn metadata_ssz() -> Vec<u8> {
    let mut out = 1u64.to_le_bytes().to_vec();
    out.extend_from_slice(&[0u8; 9]);
    out
}

type RpcEvent = request_response::Event<Vec<u8>, (StreamProtocol, Vec<u8>)>;

fn on_rpc(swarm: &mut Swarm<Behaviour>, st: &mut State, beacon: &Beacon, which: &str, ev: RpcEvent) {
    match ev {
        request_response::Event::Message { message, .. } => match message {
            request_response::Message::Response { request_id, response } => {
                if let Some(reply) = st.requests.remove(&request_id) {
                    let _ = reply.send(Ok(response));
                }
            }
            request_response::Message::Request { channel, .. } => {
                let b = swarm.behaviour_mut();
                let _ = match which {
                    "status" => b.status.send_response(
                        channel,
                        (StreamProtocol::new(STATUS_V1), beacon.status().to_ssz()),
                    ),
                    "metadata" => b
                        .metadata
                        .send_response(channel, (StreamProtocol::new(METADATA_V2), metadata_ssz())),
                    "ping" => b.ping.send_response(
                        channel,
                        (StreamProtocol::new(PING_V1), 1u64.to_le_bytes().to_vec()),
                    ),
                    _ => Ok(()),
                };
            }
        },
        request_response::Event::OutboundFailure {
            request_id, error, ..
        } => {
            if let Some(reply) = st.requests.remove(&request_id) {
                let _ = reply.send(Err(request_error_type(&error)));
            }
        }
        request_response::Event::InboundFailure { .. } | request_response::Event::ResponseSent { .. } => {}
    }
}

fn on_event(swarm: &mut Swarm<Behaviour>, st: &mut State, beacon: &Beacon, ev: SwarmEvent<BehaviourEvent>) {
    match ev {
        SwarmEvent::ConnectionEstablished {
            peer_id,
            connection_id,
            endpoint,
            ..
        } => {
            let direction = if endpoint.is_dialer() {
                "Outbound"
            } else {
                "Inbound"
            };
            st.connections.insert(connection_id, direction);
            CRAWLER.peer_connects.inc();
            update_peer_metrics(st);
            for reply in st.dials.remove(&peer_id).unwrap_or_default() {
                let _ = reply.send(Ok(()));
            }
        }
        SwarmEvent::OutgoingConnectionError {
            peer_id: Some(peer_id),
            error,
            ..
        } => {
            for reply in st.dials.remove(&peer_id).unwrap_or_default() {
                let _ = reply.send(Err(error.to_string()));
            }
        }
        SwarmEvent::ConnectionClosed {
            peer_id,
            connection_id,
            num_established,
            ..
        } => {
            st.connections.remove(&connection_id);
            CRAWLER.peer_disconnects.inc();
            update_peer_metrics(st);
            if num_established == 0 {
                st.agents.remove(&peer_id);
                st.identify_waiters.remove(&peer_id);
            }
        }
        SwarmEvent::Behaviour(BehaviourEvent::Identify(identify::Event::Received {
            peer_id, info, ..
        })) => {
            let identity = Identity {
                agent: info.agent_version,
                protocols: info.protocols,
            };
            for w in st.identify_waiters.remove(&peer_id).unwrap_or_default() {
                let _ = w.send(identity.clone());
            }
            st.agents.insert(peer_id, identity);
        }
        SwarmEvent::Behaviour(BehaviourEvent::Status(ev)) => on_rpc(swarm, st, beacon, "status", ev),
        SwarmEvent::Behaviour(BehaviourEvent::Metadata(ev)) => on_rpc(swarm, st, beacon, "metadata", ev),
        SwarmEvent::Behaviour(BehaviourEvent::Ping(ev)) => on_rpc(swarm, st, beacon, "ping", ev),
        SwarmEvent::Behaviour(BehaviourEvent::Goodbye(ev)) => on_rpc(swarm, st, beacon, "goodbye", ev),
        _ => {}
    }
}

// ethcore's host only sets the `(direction, state)` series that have connections, so a series keeps its last
// value once its connections close.
fn update_peer_metrics(st: &State) {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for direction in st.connections.values() {
        *counts.entry(direction).or_default() += 1;
    }
    for (direction, count) in counts {
        CRAWLER
            .peers
            .with_label_values(&[direction, "connected"])
            .set(count as f64);
    }
}

fn client_from_string(version: &str) -> String {
    const IDS: &[&str] = &[
        "tysm",
        "caplin",
        "lighthouse",
        "nimbus",
        "teku",
        "prysm",
        "lodestar",
        "grandine",
        "silver",
        "geth",
        "besu",
        "nethermind",
        "erigon",
        "reth",
        "ethereumjs",
        "ethrex",
    ];
    let lower = version.to_lowercase();
    if let Some(id) = IDS.iter().find(|id| lower.contains(*id)) {
        return (*id).to_string();
    }
    if let Some((name, rest)) = lower.split_once('/') {
        let valid_name = (2..=32).contains(&name.len())
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        let rest = rest.strip_prefix('v').unwrap_or(rest);
        if valid_name && rest.starts_with(|c: char| c.is_ascii_digit()) {
            return name.to_string();
        }
    }
    UNKNOWN.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_map_to_ethcore_client_names() {
        assert_eq!(
            client_from_string("Lighthouse/v8.0.0-abc/x86_64-linux"),
            "lighthouse"
        );
        assert_eq!(client_from_string("erigon/caplin"), "caplin");
        assert_eq!(client_from_string("ethlambda/v1.0.0"), "ethlambda");
        assert_eq!(client_from_string("whatever"), "unknown");
    }
}
