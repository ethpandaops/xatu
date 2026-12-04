use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, anyhow};
use tokio::sync::Semaphore;
use xatu_common::output;
use xatu_proto::xatu::CoordinateExecutionNodeRecordsRequest;

use crate::{
    cache::SharedCache,
    config::{CoordinatorConfig, StaticConfig, XatuCoordinatorConfig},
    context::{Context, CoordinatorRpc, record},
    devnet,
    metrics::{STATIC_METRICS, XATU_METRICS},
    peer,
};

const SEED_PEER_RETRY: Duration = Duration::from_secs(60);
const COORDINATE_INTERVAL: Duration = Duration::from_secs(300);
const METRICS_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) enum Coordinator {
    Static(StaticConfig),
    Xatu(XatuCoordinatorConfig, Arc<CoordinatorRpc>),
}

impl Coordinator {
    pub(crate) async fn new(config: &CoordinatorConfig) -> Result<Self> {
        match config.coordinator_type.as_str() {
            "static" => {
                let cfg: StaticConfig = output::decode(&config.config)?;
                cfg.validate()?;
                Ok(Self::Static(cfg))
            }
            "xatu" => {
                let mut cfg: XatuCoordinatorConfig = output::decode(&config.config)?;
                cfg.validate()?;
                if let Some(url) = cfg.network_config.as_ref().map(|n| n.url.clone())
                    && !url.is_empty()
                {
                    tracing::info!(url = %xatu_common::redact::origin(&url), "Fetching network configuration from URL");
                    let devnet = devnet::fetch(&url)
                        .await
                        .map_err(|e| anyhow!("failed to fetch network config: {e:#}"))?;
                    cfg.network_ids = vec![devnet.chain_id];
                    cfg.fork_id_hashes = vec![devnet.fork_id_hash_hex()];
                    cfg.enodes = devnet.enodes;
                    tracing::info!(
                        chain_id = devnet.chain_id,
                        fork_id_hash = %cfg.fork_id_hashes[0],
                        boot_nodes = devnet.boot_nodes,
                        enodes = cfg.enodes.len(),
                        "Applied network configuration from URL"
                    );
                    cfg.validate()?;
                }
                let rpc = Arc::new(CoordinatorRpc::new(&cfg.address, cfg.tls, &cfg.headers)?);
                Ok(Self::Xatu(cfg, rpc))
            }
            other => Err(anyhow!("coordinator type {other} is unknown")),
        }
    }

    pub(crate) fn status_reporter(&self) -> Option<Arc<CoordinatorRpc>> {
        match self {
            Self::Static(_) => None,
            Self::Xatu(_, rpc) => Some(rpc.clone()),
        }
    }

    pub(crate) fn start(self, ctx: Arc<Context>, name: String) {
        match self {
            Self::Static(cfg) => start_static(&cfg, &ctx),
            Self::Xatu(cfg, rpc) => start_xatu(cfg, rpc, ctx, name),
        }
    }
}

fn start_static(cfg: &StaticConfig, ctx: &Arc<Context>) {
    let cache = SharedCache::new();
    let slots = usize::try_from(cfg.max_concurrent_peers)
        .ok()
        .filter(|n| *n > 0)
        .map(|n| Arc::new(Semaphore::new(n)));
    let connected: Arc<Mutex<HashMap<String, bool>>> = Arc::new(Mutex::new(
        cfg.node_records.iter().map(|r| (r.clone(), false)).collect(),
    ));
    for record in cfg.node_records.clone() {
        let (ctx, cache, slots, connected) = (ctx.clone(), cache.clone(), slots.clone(), connected.clone());
        let retry = cfg.retry_interval;
        tokio::spawn(async move {
            loop {
                let permit = match &slots {
                    Some(s) => s.clone().acquire_owned().await.ok(),
                    None => None,
                };
                let res = Box::pin(async {
                    let peer = peer::connect(ctx.clone(), cache.clone(), &record).await?;
                    set_connected(&connected, &record, true);
                    let err = Box::pin(peer.run()).await;
                    Err::<(), _>(err)
                })
                .await;
                set_connected(&connected, &record, false);
                drop(permit);
                if let Err(e) = res {
                    tracing::debug!(error = %e, node_record = %record, "peer failed");
                }
                tokio::time::sleep(retry).await;
            }
        });
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(METRICS_INTERVAL);
        loop {
            tick.tick().await;
            let (up, total) = {
                let map = connected.lock().unwrap_or_else(PoisonError::into_inner);
                (map.values().filter(|c| **c).count(), map.len())
            };
            STATIC_METRICS
                .peers
                .with_label_values(&["connected"])
                .set(up as f64);
            STATIC_METRICS
                .peers
                .with_label_values(&["disconnected"])
                .set((total - up) as f64);
        }
    });
}

fn set_connected(map: &Mutex<HashMap<String, bool>>, record: &str, value: bool) {
    map.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(record.to_string(), value);
}

struct XatuPeer {
    record: String,
    connected: AtomicBool,
    attempts: AtomicU32,
    retry_delay: AtomicU64,
    stopped: AtomicBool,
}

impl XatuPeer {
    fn start(self: &Arc<Self>, ctx: Arc<Context>, cache: SharedCache) {
        let this = self.clone();
        tokio::spawn(async move {
            this.attempts.fetch_add(1, Ordering::Relaxed);
            loop {
                if this.stopped.load(Ordering::Acquire) {
                    tracing::debug!(node_record = %this.record, "peer stopped");
                    return;
                }
                let res = Box::pin(async {
                    let peer = peer::connect(ctx.clone(), cache.clone(), &this.record).await?;
                    this.connected.store(true, Ordering::Relaxed);
                    Err::<(), _>(Box::pin(peer.run()).await)
                })
                .await;
                this.connected.store(false, Ordering::Relaxed);
                if let Err(e) = res {
                    tracing::debug!(error = %e, node_record = %this.record, "peer failed");
                }
                if this.stopped.load(Ordering::Acquire) {
                    continue;
                }
                this.attempts.fetch_add(1, Ordering::Relaxed);
                tokio::time::sleep(Duration::from_secs(this.retry_delay.load(Ordering::Relaxed))).await;
            }
        });
    }
}

fn start_xatu(cfg: XatuCoordinatorConfig, rpc: Arc<CoordinatorRpc>, ctx: Arc<Context>, name: String) {
    let cache = SharedCache::new();
    cache.spawn_metrics();
    let peers: Arc<Mutex<HashMap<String, Arc<XatuPeer>>>> = Arc::default();
    let new_peer = |record: &str, retry: Duration| {
        Arc::new(XatuPeer {
            record: record.to_string(),
            connected: AtomicBool::new(false),
            attempts: AtomicU32::new(0),
            retry_delay: AtomicU64::new(retry.as_secs()),
            stopped: AtomicBool::new(false),
        })
    };
    if !cfg.enodes.is_empty() {
        tracing::info!(
            count = cfg.enodes.len(),
            "Adding seed peers from network config enodes"
        );
        let mut map = peers.lock().unwrap_or_else(PoisonError::into_inner);
        for enode in &cfg.enodes {
            if !map.contains_key(enode) {
                let p = new_peer(enode, SEED_PEER_RETRY);
                p.start(ctx.clone(), cache.clone());
                map.insert(enode.clone(), p);
            }
        }
        tracing::info!(
            started = map.len(),
            total = cfg.enodes.len(),
            "Started seed peers from network config"
        );
    }
    let metrics_peers = peers.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(METRICS_INTERVAL);
        loop {
            tick.tick().await;
            let map = metrics_peers.lock().unwrap_or_else(PoisonError::into_inner);
            let up = map
                .values()
                .filter(|p| p.connected.load(Ordering::Relaxed))
                .count();
            let attempts: u64 = map
                .values()
                .map(|p| u64::from(p.attempts.load(Ordering::Relaxed)))
                .sum();
            XATU_METRICS
                .peers
                .with_label_values(&["connected"])
                .set(up as f64);
            XATU_METRICS
                .peers
                .with_label_values(&["disconnected"])
                .set((map.len() - up) as f64);
            XATU_METRICS
                .connection_attempts
                .with_label_values::<&str>(&[])
                .set(attempts as f64);
        }
    });
    let fork_id_hashes: Vec<Vec<u8>> = cfg
        .fork_id_hashes
        .iter()
        .map(|h| hex::decode(h.get(2..).unwrap_or_default()).unwrap_or_default())
        .collect();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(COORDINATE_INTERVAL);
        loop {
            tick.tick().await;
            let records = {
                let map = peers.lock().unwrap_or_else(PoisonError::into_inner);
                map.values()
                    .map(|p| {
                        record(
                            &p.record,
                            p.connected.load(Ordering::Relaxed),
                            p.attempts.load(Ordering::Relaxed),
                        )
                    })
                    .collect()
            };
            let req = CoordinateExecutionNodeRecordsRequest {
                node_records: records,
                limit: cfg.max_peers,
                network_ids: cfg.network_ids.clone(),
                fork_id_hashes: fork_id_hashes.clone(),
                client_id: name.clone(),
                capabilities: cfg.capabilities.clone(),
            };
            let res = match rpc.coordinate(req).await {
                Ok(res) => res,
                Err(e) => {
                    tracing::error!(error = %e, "failed to coordinate execution node records");
                    continue;
                }
            };
            let retry = Duration::from_secs(u64::from(res.retry_delay));
            let mut map = peers.lock().unwrap_or_else(PoisonError::into_inner);
            map.retain(|record, peer| {
                if res.node_records.contains(record) {
                    peer.retry_delay.store(retry.as_secs(), Ordering::Relaxed);
                    true
                } else {
                    peer.stopped.store(true, Ordering::Release);
                    false
                }
            });
            for record in &res.node_records {
                if !map.contains_key(record) {
                    let p = new_peer(record, retry);
                    p.start(ctx.clone(), cache.clone());
                    map.insert(record.clone(), p);
                }
            }
        }
    });
}
