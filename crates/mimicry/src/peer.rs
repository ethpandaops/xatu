use std::{
    collections::HashMap,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use alloy_primitives::B256;
use anyhow::{Result, anyhow};
use async_trait::async_trait;
use parking_lot::Mutex;
use reth_ecies::stream::ECIESStream;
use reth_eth_wire::{HelloMessage, NewPooledTransactionHashes68, StatusMessage};
use reth_network_peers::{AnyNode, NodeRecord, pk2id};
use tokio::net::TcpStream;
use tracing::Instrument;
use xatu_common::processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod};
use xatu_ethereum::devp2p;
use xatu_proto::xatu::{
    ClientMeta, ForkId,
    client_meta::{
        Ethereum,
        ethereum::{Execution, Network},
    },
};

use crate::{
    bootstrap,
    cache::SharedCache,
    client::{self, ClientHandle, Connection, SessionHandler},
    context::{Context, SessionClaim},
    events::{self, BlobAnnouncement, MempoolTransaction, PooledTransaction, Received},
    metrics::{METRICS, hash_label, normalize_label},
};

const BLOB_TX_TYPE: u8 = 3;

pub(crate) fn parse_node_record(record: &str) -> Result<NodeRecord> {
    let node: AnyNode = record.parse().map_err(|e: String| anyhow!(e))?;
    node.node_record()
        .ok_or_else(|| anyhow!("node record {record} has no TCP endpoint"))
}

#[derive(Default)]
struct PeerState {
    implementation: String,
    version: String,
    network_name: String,
    network_id: u64,
    fork_id: Option<ForkId>,
    ignore_before: Option<Instant>,
    connected_labels: Option<[String; 3]>,
}

struct PeerInner {
    ctx: Arc<Context>,
    cache: SharedCache,
    node_record: Mutex<String>,
    dialed_in_by: Option<NodeRecord>,
    state: Mutex<PeerState>,
    proc: Mutex<Option<Arc<BatchItemProcessor<TxHashItem>>>>,
}

pub(crate) struct TxHashItem {
    hash: B256,
    seen: SystemTime,
    ty: u8,
}

pub(crate) struct ConnectedPeer {
    inner: Arc<PeerInner>,
    connection: Connection,
    proc: Arc<BatchItemProcessor<TxHashItem>>,
    _claim: SessionClaim,
}

async fn check_bootstrap(ctx: &Context) -> Result<()> {
    if let Some(bootstrap) = &ctx.bootstrap {
        bootstrap
            .current_status()
            .await
            .map_err(|e| anyhow!("validate execution bootstrap RPC: {e:#}"))?;
    }
    Ok(())
}

pub(crate) async fn connect(ctx: Arc<Context>, cache: SharedCache, record: &str) -> Result<ConnectedPeer> {
    let node = parse_node_record(record)?;
    let claim = ctx
        .claim_session(node.id)
        .ok_or_else(|| anyhow!("already connected"))?;
    check_bootstrap(&ctx).await?;
    let (connection, handle) = client::dial(&node, &ctx.key).await?;
    start(ctx, cache, record.to_string(), None, connection, handle, claim).await
}

pub(crate) async fn accept(
    ctx: Arc<Context>,
    cache: SharedCache,
    stream: ECIESStream<TcpStream>,
    remote: SocketAddr,
) -> Result<ConnectedPeer> {
    let id = stream.remote_id();
    let claim = ctx
        .claim_session(id)
        .ok_or_else(|| anyhow!("already connected"))?;
    check_bootstrap(&ctx).await?;
    let node = NodeRecord {
        address: remote.ip(),
        tcp_port: 0,
        udp_port: 0,
        id,
    };
    let (connection, handle) = client::connection(stream);
    start(
        ctx,
        cache,
        node.to_string(),
        Some(node),
        connection,
        handle,
        claim,
    )
    .await
}

async fn start(
    ctx: Arc<Context>,
    cache: SharedCache,
    record: String,
    dialed_in_by: Option<NodeRecord>,
    connection: Connection,
    handle: ClientHandle,
    claim: SessionClaim,
) -> Result<ConnectedPeer> {
    let inner = Arc::new(PeerInner {
        ctx,
        cache,
        node_record: Mutex::new(record.clone()),
        dialed_in_by,
        state: Mutex::new(PeerState {
            network_name: "none".into(),
            ..PeerState::default()
        }),
        proc: Mutex::new(None),
    });
    let record = record.as_str();
    let log = xatu_common::log_context!(node_record = %record);
    let proc = log.in_scope(|| {
        BatchItemProcessor::new(
            Arc::new(Exporter {
                inner: inner.clone(),
                client: handle,
            }),
            format!(
                "{}mimicry_execution",
                xatu_common::version::implementation_lower()
            ),
            Options {
                max_queue_size: 100_000,
                batch_timeout: Duration::from_secs(1),
                export_timeout: Duration::ZERO,
                max_export_batch_size: 50_000,
                shipping_method: ShippingMethod::Async,
                workers: 1,
            },
        )
    })?;
    proc.start().instrument(log).await;
    inner.ctx.register_fetch_queue(&proc);
    *inner.proc.lock() = Some(proc.clone());
    Ok(ConnectedPeer {
        inner,
        connection,
        proc,
        _claim: claim,
    })
}

pub(crate) struct Disconnect {
    pub(crate) error: anyhow::Error,
    pub(crate) status_received: bool,
}

impl ConnectedPeer {
    pub(crate) async fn run(self) -> Disconnect {
        let hello = bootstrap::hello(
            pk2id(&self.inner.ctx.key.public_key()),
            &self.inner.ctx.client_name,
        );
        let bootstrap = self.inner.ctx.bootstrap.clone();
        let reason = Box::pin(self.connection.run(hello, self.inner.as_ref(), bootstrap)).await;
        let reason = reason.unwrap_or_else(|| "unknown".into());
        tracing::debug!(node_record = %self.inner.node_record(), reason = %reason, "disconnected from client");
        let status_received = self.inner.state.lock().connected_labels.is_some();
        self.inner.mark_disconnected(&reason);
        self.inner.proc.lock().take();
        if let Err(e) = self
            .proc
            .shutdown()
            .instrument(xatu_common::log_context!(node_record = %self.inner.node_record()))
            .await
        {
            tracing::warn!(error = %e, "failed to stop peer");
        }
        Disconnect {
            error: anyhow!("disconnected from peer (reason {reason})"),
            status_received,
        }
    }
}

impl PeerInner {
    fn node_record(&self) -> String {
        self.node_record.lock().clone()
    }

    fn dialable(&self) -> bool {
        parse_node_record(&self.node_record()).is_ok_and(|node| node.tcp_port != 0)
    }

    fn client_meta(&self) -> ClientMeta {
        let mut meta = self.ctx.client_meta();
        let state = self.state.lock();
        meta.ethereum = Some(Ethereum {
            network: Some(Network {
                name: state.network_name.clone(),
                id: state.network_id,
            }),
            execution: Some(Execution {
                fork_id: state.fork_id.clone(),
                ..Execution::default()
            }),
            consensus: None,
        });
        meta
    }

    fn should_get_transactions(&self) -> bool {
        let mut state = self.state.lock();
        match state.ignore_before {
            None => true,
            Some(t) if Instant::now() < t => false,
            Some(_) => {
                state.ignore_before = None;
                true
            }
        }
    }

    fn mark_connected(&self) {
        let mut state = self.state.lock();
        if state.connected_labels.is_some() {
            return;
        }
        let implementation = normalize_label(&state.implementation).to_string();
        let network_id = state.network_id.to_string();
        let m = &*METRICS;
        m.connected_peers
            .with_label_values(&[implementation.as_str(), network_id.as_str()])
            .inc();
        let record_hash = hash_label(&self.node_record());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        m.connected_peer_start_time
            .with_label_values(&[implementation.as_str(), network_id.as_str(), record_hash.as_str()])
            .set(now as f64);
        if self.dialed_in_by.is_some() {
            m.inbound_peers
                .with_label_values(&[implementation.as_str(), network_id.as_str()])
                .inc();
        }
        state.connected_labels = Some([implementation, network_id, record_hash]);
    }

    fn mark_disconnected(&self, reason: &str) {
        let mut state = self.state.lock();
        let m = &*METRICS;
        m.disconnects
            .with_label_values(&[normalize_label(&state.implementation), normalize_label(reason)])
            .inc();
        if let Some([implementation, network_id, record_hash]) = state.connected_labels.take() {
            m.connected_peers
                .with_label_values(&[implementation.as_str(), network_id.as_str()])
                .dec();
            if self.dialed_in_by.is_some() {
                m.inbound_peers
                    .with_label_values(&[implementation.as_str(), network_id.as_str()])
                    .dec();
            }
            let _ = m.connected_peer_start_time.remove_label_values(&[
                implementation.as_str(),
                network_id.as_str(),
                record_hash.as_str(),
            ]);
        }
    }

    async fn handle_transaction<T: MempoolTransaction>(&self, tx: &Received<T>) {
        let chain_id = self.state.lock().network_id;
        let (event, err) = events::transaction_event(tx, self.client_meta(), chain_id);
        if let Some(e) = err {
            tracing::error!(error = %e, node_record = %self.node_record(), "Failed to get extra transaction data");
        }
        self.ctx.handle_event(event).await;
    }

    async fn blob_announcements(&self, received_at: SystemTime, hashes: &NewPooledTransactionHashes68) {
        if !self.ctx.ethereum.blob_announcements_enabled {
            return;
        }
        let (implementation, version) = {
            let state = self.state.lock();
            (state.implementation.clone(), state.version.clone())
        };
        for (i, hash) in hashes.hashes.iter().enumerate() {
            if hashes.types.get(i) != Some(&BLOB_TX_TYPE) {
                continue;
            }
            let announcement = BlobAnnouncement {
                hash: *hash,
                size: hashes.sizes.get(i).map(|s| *s as u32),
                implementation: &implementation,
                version: &version,
            };
            let event = events::blob_announcement_event(&announcement, received_at, self.client_meta());
            self.ctx.handle_event(event).await;
        }
    }
}

impl SessionHandler for PeerInner {
    fn on_hello(&self, hello: &HelloMessage) {
        let mut state = self.state.lock();
        let mut split = hello.client_version.splitn(2, '/');
        state.implementation = split.next().unwrap_or_default().to_lowercase();
        state.version = split.next().unwrap_or_default().to_string();
        if let Some(node) = self.dialed_in_by
            && hello.port != 0
        {
            *self.node_record.lock() = NodeRecord {
                tcp_port: hello.port,
                udp_port: hello.port,
                ..node
            }
            .to_string();
        }
        tracing::debug!(
            implementation = %state.implementation,
            version = %state.version,
            "connected to client"
        );
    }

    async fn on_status(&self, hello: &HelloMessage, status: &StatusMessage) {
        let network_id = status.chain().id();
        let fork_id = status.forkid();
        let node_status = devp2p::node_status(&self.node_record(), hello, status);
        if let Some(reporter) = &self.ctx.status_reporter
            && self.dialable()
            && let Err(e) = reporter.report(&node_status).await
        {
            tracing::error!(error = %e, node_record = %self.node_record(), "failed to handle execution status");
        }
        {
            let mut state = self.state.lock();
            let override_name = &self.ctx.ethereum.override_network_name;
            state.network_name = if override_name.is_empty() {
                xatu_ethereum::networks::name(network_id)
                    .unwrap_or("unknown")
                    .to_string()
            } else {
                tracing::info!(network = %override_name, node_record = %self.node_record(), "Using override network name");
                override_name.clone()
            };
            state.network_id = network_id;
            state.fork_id = Some(ForkId {
                hash: format!("0x{}", alloy_primitives::hex::encode(fork_id.hash.0)),
                next: fork_id.next.to_string(),
            });
            tracing::debug!(
                network = %state.network_name,
                fork_id_hash = %format!("0x{}", alloy_primitives::hex::encode(fork_id.hash.0)),
                fork_id_next = fork_id.next,
                "got client status"
            );
        }
        let event = events::node_record_event(&node_status, self.client_meta());
        self.ctx.handle_event(event).await;
        self.mark_connected();
        self.state.lock().ignore_before = Some(Instant::now() + self.ctx.capture_delay);
    }

    async fn on_announcement(&self, hashes: NewPooledTransactionHashes68) {
        if self.ctx.stopping() || !self.should_get_transactions() {
            return;
        }
        let now = SystemTime::now();
        self.blob_announcements(now, &hashes).await;
        let items: Vec<Arc<TxHashItem>> = hashes
            .hashes
            .iter()
            .enumerate()
            .filter(|(_, hash)| !self.cache.contains(hash))
            .map(|(i, hash)| {
                Arc::new(TxHashItem {
                    hash: *hash,
                    seen: now,
                    ty: hashes.types.get(i).copied().unwrap_or_default(),
                })
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let proc = self.proc.lock().clone();
        if let Some(proc) = proc
            && let Err(e) = proc.write(items).await
        {
            tracing::error!(error = %e, node_record = %self.node_record(), "failed processing event");
        }
    }

    async fn on_transactions(&self, txs: Vec<Received<events::BroadcastTransaction>>) {
        if !self.should_get_transactions() {
            return;
        }
        for tx in &txs {
            if !self.cache.get_or_set(tx.hash()) {
                self.handle_transaction(tx).await;
            }
        }
    }
}

struct Exporter {
    inner: Arc<PeerInner>,
    client: ClientHandle,
}

#[async_trait]
impl ItemExporter<TxHashItem> for Exporter {
    async fn export_items(&self, items: &[Arc<TxHashItem>]) -> Result<()> {
        self.fetch_batch(items).await;
        Ok(())
    }
}

impl Exporter {
    async fn fetch_batch(&self, items: &[Arc<TxHashItem>]) {
        let mut blob = Vec::new();
        let mut other = Vec::new();
        let mut seen = HashMap::with_capacity(items.len());
        for item in items {
            if self.inner.cache.contains(&item.hash) {
                continue;
            }
            seen.insert(item.hash, item.seen);
            if item.ty == BLOB_TX_TYPE {
                blob.push(item.hash);
            } else {
                other.push(item.hash);
            }
        }
        let chunks = blob
            .chunks(self.inner.ctx.ethereum.blob_batch_size())
            .chain(other.chunks(self.inner.ctx.ethereum.tx_batch_size()));
        let mut received = Vec::new();
        for chunk in chunks {
            let request = self.client.request_pooled_transactions(chunk.to_vec()).await;
            self.handle(&received, &seen).await;
            received = match request.response().await {
                Ok(txs) => txs,
                Err(e) => {
                    let message = if e.is::<client::DecodeError>() {
                        "Failed to decode pooled transactions"
                    } else {
                        "Failed to get pooled transactions"
                    };
                    tracing::warn!(error = %e, node_record = %self.inner.node_record(), "{message}");
                    Vec::new()
                }
            };
        }
        self.handle(&received, &seen).await;
    }

    async fn handle(&self, txs: &[Received<PooledTransaction>], seen: &HashMap<B256, SystemTime>) {
        for tx in txs {
            let hash = tx.hash();
            if self.inner.cache.get_or_set(hash) {
                continue;
            }
            if !seen.contains_key(&hash) {
                tracing::error!(hash = %hash, node_record = %self.inner.node_record(), "Failed to find seen time for transaction");
            }
            self.inner.handle_transaction(tx).await;
        }
    }
}
