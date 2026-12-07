use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, anyhow};
use futures::future::BoxFuture;
use parking_lot::Mutex;
use tokio::sync::Semaphore;
use xatu_common::output;
use xatu_ethereum::rpcbootstrap::Bootstrap;
use xatu_proto::xatu::{CoordinateExecutionNodeRecordsRequest, CoordinateExecutionNodeRecordsResponse};

use crate::{
    Tasks,
    cache::SharedCache,
    config::{CoordinatorConfig, StaticConfig, XatuCoordinatorConfig},
    context::{Context, CoordinatorRpc, record},
    devnet,
    metrics::{STATIC_METRICS, XATU_METRICS},
    peer,
};

const SEED_PEER_RETRY: Duration = Duration::from_secs(60);
const MAX_RETRY_DELAY: Duration = Duration::from_secs(300);
const HELD_SESSION: Duration = Duration::from_mins(1);
const COORDINATE_INTERVAL: Duration = Duration::from_secs(300);
const METRICS_INTERVAL: Duration = Duration::from_secs(5);

pub(crate) enum Coordinator {
    Static(StaticConfig),
    Xatu(XatuCoordinatorConfig, Arc<CoordinatorRpc>),
}

impl Coordinator {
    pub(crate) async fn new(config: &CoordinatorConfig, bootstrap_rpc_url: &str) -> Result<Self> {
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
                    cfg.fork_id_hashes = devnet.fork_id_hashes;
                    if !bootstrap_rpc_url.is_empty() {
                        let _ = Bootstrap::shared_with_chain(bootstrap_rpc_url, devnet.execution);
                    }
                    cfg.enodes = devnet.enodes;
                    tracing::info!(
                        chain_id = devnet.chain_id,
                        fork_id_hashes = xatu_common::logging::list(&cfg.fork_id_hashes),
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

    pub(crate) fn start(self, ctx: Arc<Context>, name: String, cache: SharedCache, tasks: &Tasks) {
        match self {
            Self::Static(cfg) => start_static(&cfg, &ctx, &cache, tasks),
            Self::Xatu(cfg, rpc) => start_xatu(cfg, rpc, ctx, name, cache, tasks),
        }
    }
}

fn start_static(cfg: &StaticConfig, ctx: &Arc<Context>, cache: &SharedCache, tasks: &Tasks) {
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
        tasks.spawn(async move {
            loop {
                let permit = match &slots {
                    Some(s) => s.clone().acquire_owned().await.ok(),
                    None => None,
                };
                let res = Box::pin(async {
                    let peer = peer::connect(ctx.clone(), cache.clone(), &record).await?;
                    set_connected(&connected, &record, true);
                    let end = Box::pin(peer.run()).await;
                    Err::<(), _>(end.error)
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
    tasks.spawn(async move {
        let mut tick = tokio::time::interval(METRICS_INTERVAL);
        loop {
            tick.tick().await;
            let (up, total) = {
                let map = connected.lock();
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
    map.lock().insert(record.to_string(), value);
}

type Session = Arc<dyn Fn(Arc<XatuPeer>) -> BoxFuture<'static, bool> + Send + Sync>;

struct XatuPeer {
    record: String,
    seed: bool,
    connected: AtomicBool,
    attempts: AtomicU32,
    retry_delay: AtomicU64,
    stopped: AtomicBool,
}

impl XatuPeer {
    fn start(record: &str, seed: bool, retry: Duration, session: &Session, tasks: &Tasks) -> Arc<Self> {
        let peer = Arc::new(Self {
            record: record.to_string(),
            seed,
            connected: AtomicBool::new(false),
            attempts: AtomicU32::new(0),
            retry_delay: AtomicU64::new(retry.as_secs()),
            stopped: AtomicBool::new(false),
        });
        tasks.spawn(peer.clone().retry(session.clone()));
        peer
    }

    async fn retry(self: Arc<Self>, session: Session) {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        let mut failures = 0;
        loop {
            if self.stopped.load(Ordering::Acquire) {
                tracing::debug!(node_record = %self.record, "peer stopped");
                return;
            }
            let started = tokio::time::Instant::now();
            let status_received = session(self.clone()).await;
            if self.stopped.load(Ordering::Acquire) {
                continue;
            }
            self.attempts.fetch_add(1, Ordering::Relaxed);
            let held = status_received && started.elapsed() >= HELD_SESSION;
            failures = if held { 0 } else { failures + 1 };
            tokio::time::sleep(self.backoff(failures)).await;
        }
    }

    fn backoff(&self, failures: u32) -> Duration {
        let base = Duration::from_secs(self.retry_delay.load(Ordering::Relaxed));
        base.saturating_mul(2u32.saturating_pow(failures.saturating_sub(1)))
            .min(MAX_RETRY_DELAY.max(base))
    }
}

fn dial(ctx: Arc<Context>, cache: SharedCache) -> Session {
    Arc::new(move |target: Arc<XatuPeer>| {
        let (ctx, cache) = (ctx.clone(), cache.clone());
        Box::pin(async move {
            let res = Box::pin(async {
                let peer = peer::connect(ctx, cache, &target.record).await?;
                target.connected.store(true, Ordering::Relaxed);
                Ok::<_, anyhow::Error>(Box::pin(peer.run()).await)
            })
            .await;
            target.connected.store(false, Ordering::Relaxed);
            let (error, status_received) = match res {
                Ok(end) => (end.error, end.status_received),
                Err(e) => (e, false),
            };
            tracing::debug!(error = %error, node_record = %target.record, "peer failed");
            status_received
        })
    })
}

fn apply_coordination(
    peers: &mut HashMap<String, Arc<XatuPeer>>,
    res: &CoordinateExecutionNodeRecordsResponse,
    session: &Session,
    tasks: &Tasks,
) {
    let retry = Duration::from_secs(u64::from(res.retry_delay));
    peers.retain(|record, peer| {
        if peer.seed || res.node_records.contains(record) {
            peer.retry_delay.store(retry.as_secs(), Ordering::Relaxed);
            true
        } else {
            peer.stopped.store(true, Ordering::Release);
            false
        }
    });
    for record in &res.node_records {
        if !peers.contains_key(record) {
            peers.insert(
                record.clone(),
                XatuPeer::start(record, false, retry, session, tasks),
            );
        }
    }
}

fn start_xatu(
    cfg: XatuCoordinatorConfig,
    rpc: Arc<CoordinatorRpc>,
    ctx: Arc<Context>,
    name: String,
    cache: SharedCache,
    tasks: &Tasks,
) {
    cache.spawn_metrics(tasks);
    let session = dial(ctx, cache);
    let peers: Arc<Mutex<HashMap<String, Arc<XatuPeer>>>> = Arc::default();
    if !cfg.enodes.is_empty() {
        tracing::info!(
            count = cfg.enodes.len(),
            "Adding seed peers from network config enodes"
        );
        let mut map = peers.lock();
        for enode in &cfg.enodes {
            if !map.contains_key(enode) {
                map.insert(
                    enode.clone(),
                    XatuPeer::start(enode, true, SEED_PEER_RETRY, &session, tasks),
                );
            }
        }
        tracing::info!(
            started = map.len(),
            total = cfg.enodes.len(),
            "Started seed peers from network config"
        );
    }
    let metrics_peers = peers.clone();
    tasks.spawn(async move {
        let mut tick = tokio::time::interval(METRICS_INTERVAL);
        loop {
            tick.tick().await;
            let map = metrics_peers.lock();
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
    let coordinate_tasks = tasks.clone();
    tasks.spawn(async move {
        let mut tick = tokio::time::interval(COORDINATE_INTERVAL);
        loop {
            tick.tick().await;
            let records = {
                let map = peers.lock();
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
            let mut map = peers.lock();
            apply_coordination(&mut map, &res, &session, &coordinate_tasks);
        }
    });
}

#[cfg(test)]
mod tests {
    use tokio::time::Instant;

    use super::*;

    const SEED: &str = "enode://f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e88558636b@1.2.3.4:30303";
    const OTHER: &str = "enode://f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e88558636b@1.2.3.5:30303";

    type Dials = Arc<Mutex<Vec<(String, Instant)>>>;

    fn scripted(
        held_after_status: impl Fn(usize) -> Option<Duration> + Send + Sync + 'static,
    ) -> (Session, Dials) {
        let dials: Dials = Arc::default();
        let log = dials.clone();
        let session: Session = Arc::new(move |peer: Arc<XatuPeer>| {
            let mut dials = log.lock();
            dials.push((peer.record.clone(), Instant::now()));
            let held = held_after_status(dials.len());
            Box::pin(async move {
                if let Some(held) = held {
                    tokio::time::sleep(held).await;
                }
                held.is_some()
            })
        });
        (session, dials)
    }

    fn response(records: &[&str]) -> CoordinateExecutionNodeRecordsResponse {
        CoordinateExecutionNodeRecordsResponse {
            node_records: records.iter().map(ToString::to_string).collect(),
            retry_delay: 5,
        }
    }

    fn dial_times(dials: &Dials, record: &str) -> Vec<Instant> {
        dials
            .lock()
            .iter()
            .filter(|(r, _)| r == record)
            .map(|(_, at)| *at)
            .collect()
    }

    fn gaps(dials: &Dials, record: &str) -> Vec<u64> {
        dial_times(dials, record)
            .windows(2)
            .map(|w| (w[1] - w[0]).as_secs())
            .collect()
    }

    #[tokio::test(start_paused = true)]
    async fn seed_peer_keeps_retrying_with_growing_delays_after_the_coordinator_drops_it() {
        let (session, dials) = scripted(|_| None);
        let tasks = Tasks::default();
        let mut peers = HashMap::from([(
            SEED.to_string(),
            XatuPeer::start(SEED, true, SEED_PEER_RETRY, &session, &tasks),
        )]);
        apply_coordination(&mut peers, &response(&[SEED]), &session, &tasks);

        tokio::time::sleep(COORDINATE_INTERVAL).await;
        apply_coordination(&mut peers, &response(&[OTHER]), &session, &tasks);
        tokio::time::sleep(Duration::from_mins(15)).await;

        assert!(peers.contains_key(SEED));
        assert_eq!(gaps(&dials, SEED), [5, 10, 20, 40, 80, 160, 300, 300]);
    }

    #[tokio::test(start_paused = true)]
    async fn coordinator_drops_peers_it_assigned() {
        let (session, dials) = scripted(|_| None);
        let tasks = Tasks::default();
        let mut peers = HashMap::new();
        apply_coordination(&mut peers, &response(&[OTHER]), &session, &tasks);

        tokio::time::sleep(Duration::from_secs(1)).await;
        apply_coordination(&mut peers, &response(&[]), &session, &tasks);
        tokio::time::sleep(Duration::from_mins(15)).await;

        assert!(peers.is_empty());
        assert_eq!(dial_times(&dials, OTHER).len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_seed_session_that_holds_resets_the_backoff() {
        let (session, dials) = scripted(|dial| (dial == 4).then_some(Duration::from_hours(1)));
        let tasks = Tasks::default();
        let _peer = XatuPeer::start(SEED, true, SEED_PEER_RETRY, &session, &tasks);

        tokio::time::sleep(Duration::from_secs(4_300)).await;

        assert_eq!(gaps(&dials, SEED), [60, 120, 240, 3_660, 60, 120]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_seed_dropping_right_after_status_backs_off() {
        let (session, dials) = scripted(|_| Some(Duration::from_secs(6)));
        let tasks = Tasks::default();
        let _peer = XatuPeer::start(SEED, true, SEED_PEER_RETRY, &session, &tasks);

        tokio::time::sleep(Duration::from_mins(20)).await;

        assert_eq!(gaps(&dials, SEED), [66, 126, 246, 306, 306]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_coordinator_peer_dropping_right_after_status_backs_off() {
        let (session, dials) = scripted(|_| Some(Duration::from_secs(6)));
        let tasks = Tasks::default();
        let mut peers = HashMap::new();

        for _ in 0..6 {
            apply_coordination(&mut peers, &response(&[OTHER]), &session, &tasks);
            tokio::time::sleep(COORDINATE_INTERVAL).await;
        }

        assert_eq!(gaps(&dials, OTHER), [11, 16, 26, 46, 86, 166, 306, 306, 306, 306]);
    }

    #[tokio::test(start_paused = true)]
    async fn stopping_the_tasks_ends_every_static_peer_loop() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let dials = Arc::new(AtomicU32::new(0));
        let accepted = dials.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                accepted.fetch_add(1, Ordering::Relaxed);
                drop(stream);
            }
        });
        let key = SEED.trim_start_matches("enode://").split('@').next().unwrap();
        let config = StaticConfig {
            retry_interval: Duration::from_secs(1),
            max_concurrent_peers: 0,
            node_records: vec![format!("enode://{key}@127.0.0.1:{port}")],
        };
        let ctx = Arc::new(Context::new(
            xatu_proto::xatu::ClientMeta::default(),
            Vec::new(),
            crate::config::EthereumConfig::default(),
            Duration::ZERO,
            secp256k1::SecretKey::new(&mut rand::rng()),
            None,
            None,
        ));
        let tasks = Tasks::default();
        Coordinator::Static(config).start(ctx, "test".into(), SharedCache::new(), &tasks);
        tokio::time::sleep(Duration::from_secs(10)).await;

        let stopped = tokio::time::timeout(Duration::from_secs(60), tasks.stop()).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let before = dials.load(Ordering::Relaxed);
        tokio::time::sleep(Duration::from_secs(60)).await;

        assert!(stopped.is_ok());
        assert!(before > 0);
        assert_eq!(dials.load(Ordering::Relaxed), before);
    }
}
