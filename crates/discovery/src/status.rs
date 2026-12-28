use std::{
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use secp256k1::SecretKey;
use tokio::sync::SetOnce;
use tokio::time::sleep;
use tokio_util::sync::CancellationToken;
use xatu_ethereum::rpcbootstrap::Bootstrap;
use xatu_proto::xatu::{ConsensusNodeStatus, ExecutionNodeStatus};

use crate::{
    config::{ConsensusConfig, ExecutionConfig},
    consensus::Crawler,
    execution::{self, Failure},
    metrics::METRICS,
};

pub(crate) type ExecutionHandler =
    Arc<dyn Fn(ExecutionNodeStatus) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;
pub(crate) type ConsensusHandler =
    Arc<dyn Fn(ConsensusNodeStatus) -> futures::future::BoxFuture<'static, ()> + Send + Sync>;

pub(crate) struct Status {
    execution: ExecutionConfig,
    consensus: ConsensusConfig,
    key: SecretKey,
    active_execution: Arc<AtomicI64>,
    active_consensus: Arc<AtomicI64>,
    crawler: Arc<SetOnce<Arc<Crawler>>>,
    on_execution: ExecutionHandler,
    on_consensus: ConsensusHandler,
    cancel: CancellationToken,
}

impl Status {
    pub(crate) fn new(
        execution: ExecutionConfig,
        consensus: ConsensusConfig,
        crawler: Arc<SetOnce<Arc<Crawler>>>,
        on_execution: ExecutionHandler,
        on_consensus: ConsensusHandler,
        cancel: CancellationToken,
    ) -> Self {
        Self {
            execution,
            consensus,
            key: SecretKey::new(&mut rand::rng()),
            active_execution: Arc::new(AtomicI64::new(0)),
            active_consensus: Arc::new(AtomicI64::new(0)),
            crawler,
            on_execution,
            on_consensus,
            cancel,
        }
    }

    pub(crate) fn active_execution(&self) -> i64 {
        self.active_execution.load(Ordering::Relaxed)
    }

    pub(crate) fn active_consensus(&self) -> i64 {
        self.active_consensus.load(Ordering::Relaxed)
    }

    pub(crate) async fn wait_idle(&self, limit: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + limit;
        while self.active_execution() > 0 || self.active_consensus() > 0 {
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            sleep(Duration::from_millis(20)).await;
        }
        true
    }

    pub(crate) fn add_execution_node_records(&self, records: Vec<String>) {
        add_active(&self.active_execution, "execution", records.len() as i64);
        for record in records {
            let cfg = self.execution.clone();
            let key = self.key;
            let handler = self.on_execution.clone();
            let cancel = self.cancel.clone();
            let active = self.active_execution.clone();
            tokio::spawn(xatu_common::logging::in_task_context(async move {
                if !cancel.is_cancelled() {
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        () = dial_execution(&record, &cfg, &key, &handler, &cancel) => {}
                    }
                }
                add_active(&active, "execution", -1);
            }));
        }
    }

    pub(crate) fn add_consensus_node_records(&self, records: Vec<String>) {
        add_active(&self.active_consensus, "consensus", records.len() as i64);
        for record in records {
            let crawler = self.crawler.clone();
            let handler = self.on_consensus.clone();
            let cancel = self.cancel.clone();
            let active = self.active_consensus.clone();
            let wait = self.consensus.connection_timeout;
            tokio::spawn(xatu_common::logging::in_task_context(async move {
                let crawler = tokio::select! {
                    () = cancel.cancelled() => None,
                    () = sleep(wait) => None,
                    c = crawler.wait() => Some(c.clone()),
                };
                if let Some(crawler) = crawler.filter(|_| !cancel.is_cancelled()) {
                    let result = match crawler.crawl(&record) {
                        Ok(rx) => tokio::select! {
                            () = cancel.cancelled() => None,
                            r = rx => Some(r),
                        },
                        Err(e) => {
                            tracing::debug!(error = %e, module = crate::MODULE_P2P, "failed to create consensus peer");
                            None
                        }
                    };
                    if let Some(r) = result {
                        let connected = match r {
                            Ok(status) => {
                                handler(status).await;
                                true
                            }
                            Err(_) => false,
                        };
                        let label = if connected { "success" } else { "failed" };
                        METRICS
                            .dialed_node_records
                            .with_label_values(&[label, "consensus"])
                            .inc();
                    }
                } else if !cancel.is_cancelled() {
                    tracing::error!(module = crate::MODULE_P2P, "consensus crawler not initialized");
                }
                add_active(&active, "consensus", -1);
            }));
        }
    }
}

fn add_active(active: &AtomicI64, layer: &str, delta: i64) {
    let now = active.fetch_add(delta, Ordering::Relaxed) + delta;
    METRICS.active_dialing.with_label_values(&[layer]).set(now as f64);
}

async fn dial_execution(
    record: &str,
    cfg: &ExecutionConfig,
    key: &SecretKey,
    handler: &ExecutionHandler,
    cancel: &CancellationToken,
) {
    for attempt in 0..cfg.retry_attempts {
        if attempt > 0 {
            sleep(cfg.retry_delay).await;
        }
        if cancel.is_cancelled() {
            return;
        }
        let bootstrap = match bootstrap(&cfg.bootstrap_rpc_url).await {
            Ok(bootstrap) => bootstrap,
            Err(e) => {
                tracing::debug!(error = %e, module = crate::MODULE_P2P, "peer failed");
                continue;
            }
        };
        match Box::pin(execution::request_status(
            record,
            key,
            cfg.dial_timeout,
            bootstrap.as_deref(),
        ))
        .await
        {
            Ok(status) => {
                handler(status).await;
                METRICS
                    .dialed_node_records
                    .with_label_values(&["success", "execution"])
                    .inc();
                return;
            }
            Err(Failure::Parse(e)) => {
                tracing::debug!(error = %e, module = crate::MODULE_P2P, "peer failed");
                return;
            }
            Err(failure) => {
                tracing::debug!(error = %failure, module = crate::MODULE_P2P, "peer failed");
                METRICS
                    .dialed_node_records
                    .with_label_values(&["failed", "execution"])
                    .inc();
                METRICS
                    .dial_failures
                    .with_label_values(&["execution", failure.reason()])
                    .inc();
                if !failure.is_full_peer() {
                    return;
                }
            }
        }
    }
}

async fn bootstrap(url: &str) -> Result<Option<Arc<Bootstrap>>, String> {
    if url.is_empty() {
        return Ok(None);
    }
    let bootstrap =
        Bootstrap::shared(url).map_err(|e| format!("initialize execution bootstrap RPC: {e:#}"))?;
    bootstrap
        .current_status()
        .await
        .map_err(|e| format!("validate execution bootstrap RPC: {e:#}"))?;
    Ok(Some(bootstrap))
}

pub(crate) const STALE_INTERVAL: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use axum::{Json, Router, routing::get};
    use discv5::Enr;
    use enr::CombinedKey;
    use serde_json::json;
    use tokio::time::{Instant, timeout};

    use super::*;
    use crate::config::EthereumConfig;
    use crate::consensus::tests::{Transport, held_peer};

    async fn beacon() -> String {
        let root = format!("0x{}", "00".repeat(32));
        let checkpoint = json!({ "epoch": "0", "root": root });
        let finality = json!({ "data": {
            "previous_justified": checkpoint,
            "current_justified": checkpoint,
            "finalized": checkpoint,
        }});
        let header = json!({ "data": {
            "root": root,
            "canonical": true,
            "header": {
                "message": {
                    "slot": "0",
                    "proposer_index": "0",
                    "parent_root": root,
                    "state_root": root,
                    "body_root": root,
                },
                "signature": format!("0x{}", "00".repeat(96)),
            },
        }});
        let genesis = json!({ "data": {
            "genesis_time": "0",
            "genesis_validators_root": root,
            "genesis_fork_version": "0x00000000",
        }});
        let spec = json!({ "data": crate::beacon::tests::mainnet_spec() });
        let app = Router::new()
            .route(
                "/eth/v1/beacon/genesis",
                get(move || async move { Json(genesis) }),
            )
            .route("/eth/v1/config/spec", get(move || async move { Json(spec) }))
            .route(
                "/eth/v1/beacon/states/head/finality_checkpoints",
                get(move || async move { Json(finality) }),
            )
            .route(
                "/eth/v1/beacon/headers/head",
                get(move || async move { Json(header) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        address
    }

    #[tokio::test(start_paused = true)]
    async fn a_peer_the_crawler_skips_releases_its_worker_at_once() {
        let consensus = ConsensusConfig::default();
        let eth = EthereumConfig {
            beacon_node_address: beacon().await,
            ..EthereumConfig::default()
        };
        let cancel = CancellationToken::new();
        let crawler = Arc::new(SetOnce::new());
        let _ = crawler.set(Crawler::new(&eth, &consensus, cancel.clone()).await.unwrap());
        let status = Status::new(
            ExecutionConfig::default(),
            consensus.clone(),
            crawler,
            Arc::new(|_| Box::pin(async {})),
            Arc::new(|_| Box::pin(async {})),
            cancel,
        );
        let off_network = Enr::builder()
            .ip4(Ipv4Addr::new(1, 2, 3, 4))
            .tcp4(9000)
            .build(&CombinedKey::generate_secp256k1())
            .unwrap();

        let started = Instant::now();
        status.add_consensus_node_records(vec![off_network.to_base64()]);
        assert!(status.wait_idle(consensus.connection_timeout * 2).await);
        assert!(
            started.elapsed() < consensus.connection_timeout,
            "worker held for {:?}",
            started.elapsed()
        );
    }

    async fn skip(duration: Duration) {
        tokio::time::pause();
        tokio::time::advance(duration).await;
        tokio::time::resume();
    }

    #[tokio::test]
    async fn a_peer_is_crawled_over_the_transport_it_serves() {
        let eth = EthereumConfig {
            beacon_node_address: beacon().await,
            ..EthereumConfig::default()
        };
        let crawler = Crawler::new(&eth, &ConsensusConfig::default(), CancellationToken::new())
            .await
            .unwrap();
        for transport in [Transport::TcpYamux, Transport::TcpMplex, Transport::Quic] {
            let (peer, mut requests) = held_peer(&crawler, transport).await;
            let crawled = crawler.crawl(&peer).unwrap();
            let status = timeout(Duration::from_secs(10), async {
                requests.recv().await.unwrap().send(()).unwrap();
                crawled.await.unwrap()
            })
            .await
            .unwrap();
            assert_eq!(
                (status.node_record, status.name.as_str()),
                (peer, "Lighthouse/v8.0.0")
            );
        }
    }

    #[tokio::test]
    async fn a_crawl_finishing_after_the_connection_timeout_is_still_recorded() {
        let consensus = ConsensusConfig {
            connection_timeout: Duration::from_secs(10),
            ..ConsensusConfig::default()
        };
        let eth = EthereumConfig {
            beacon_node_address: beacon().await,
            ..EthereumConfig::default()
        };
        let cancel = CancellationToken::new();
        let crawler = Crawler::new(&eth, &consensus, cancel.clone()).await.unwrap();
        let reply_after = consensus.connection_timeout * 4 / 3;
        let (peer, mut requests) = held_peer(&crawler, Transport::TcpYamux).await;
        let ready = Arc::new(SetOnce::new());
        let _ = ready.set(crawler);
        let recorded = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let status = Status::new(
            ExecutionConfig::default(),
            consensus.clone(),
            ready,
            Arc::new(|_| Box::pin(async {})),
            Arc::new({
                let recorded = recorded.clone();
                move |s| {
                    recorded.lock().push(s);
                    Box::pin(async {})
                }
            }),
            cancel,
        );

        let started = Instant::now();
        status.add_consensus_node_records(vec![peer]);
        let release = timeout(consensus.connection_timeout, requests.recv())
            .await
            .unwrap()
            .unwrap();
        skip(reply_after).await;
        release.send(()).unwrap();
        assert!(status.wait_idle(consensus.connection_timeout * 4).await);

        assert!(started.elapsed() > consensus.connection_timeout);
        assert_eq!(recorded.lock().len(), 1);
    }

    async fn refusing_peer(reason: reth_eth_wire::DisconnectReason) -> (String, Arc<AtomicI64>) {
        let key = SecretKey::new(&mut rand::rng());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let record = reth_network_peers::NodeRecord::new(
            listener.local_addr().unwrap(),
            reth_network_peers::pk2id(&key.public_key()),
        )
        .to_string();
        let dials = Arc::new(AtomicI64::new(0));
        let counted = dials.clone();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                counted.fetch_add(1, Ordering::Relaxed);
                tokio::spawn(async move {
                    let ecies = reth_ecies::stream::ECIESStream::incoming(tcp, key).await?;
                    let (mut stream, _) = reth_eth_wire::UnauthedP2PStream::new(ecies)
                        .handshake(xatu_ethereum::rpcbootstrap::hello(
                            reth_network_peers::pk2id(&key.public_key()),
                            "Nethermind/v1.36.0",
                        ))
                        .await?;
                    stream.disconnect(reason).await?;
                    anyhow::Ok(())
                });
            }
        });
        (record, dials)
    }

    #[tokio::test]
    async fn only_a_peer_refusing_because_it_is_full_is_dialed_again() {
        let (full, full_dials) = refusing_peer(reth_eth_wire::DisconnectReason::TooManyPeers).await;
        let (useless, useless_dials) = refusing_peer(reth_eth_wire::DisconnectReason::UselessPeer).await;
        let unreachable = reth_network_peers::NodeRecord::new(
            std::net::SocketAddr::from(([127, 0, 0, 1], xatu_testutil::RefusedPort::bind().unwrap().port())),
            reth_network_peers::PeerId::random(),
        )
        .to_string();
        let execution = ExecutionConfig {
            retry_attempts: 3,
            retry_delay: Duration::from_millis(200),
            ..ExecutionConfig::default()
        };
        let status = Status::new(
            execution,
            ConsensusConfig::default(),
            Arc::new(SetOnce::new()),
            Arc::new(|_| Box::pin(async {})),
            Arc::new(|_| Box::pin(async {})),
            CancellationToken::new(),
        );

        let started = Instant::now();
        status.add_execution_node_records(vec![full, useless, unreachable]);
        assert!(status.wait_idle(Duration::from_secs(30)).await);

        assert_eq!(
            (
                full_dials.load(Ordering::Relaxed),
                useless_dials.load(Ordering::Relaxed)
            ),
            (3, 1)
        );
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }
}
