use std::{
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use secp256k1::SecretKey;
use tokio::sync::SetOnce;
use tokio::time::{sleep, timeout};
use tokio_util::sync::CancellationToken;
use xatu_common::rpcbootstrap::Bootstrap;
use xatu_proto::xatu::{ConsensusNodeStatus, ExecutionNodeStatus};

use crate::{
    config::{ConsensusConfig, ExecutionConfig},
    consensus::{CrawlOutcome, Crawler},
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
        let active = self
            .active_execution
            .fetch_add(records.len() as i64, Ordering::Relaxed)
            + records.len() as i64;
        METRICS
            .active_dialing
            .with_label_values(&["execution"])
            .set(active as f64);
        for record in records {
            let cfg = self.execution.clone();
            let key = self.key;
            let handler = self.on_execution.clone();
            let cancel = self.cancel.clone();
            let active = self.active_execution.clone();
            tokio::spawn(async move {
                if !cancel.is_cancelled() {
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        () = dial_execution(&record, &cfg, &key, &handler, &cancel) => {}
                    }
                }
                let now = active.fetch_sub(1, Ordering::Relaxed) - 1;
                METRICS
                    .active_dialing
                    .with_label_values(&["execution"])
                    .set(now as f64);
            });
        }
    }

    pub(crate) fn add_consensus_node_records(&self, records: Vec<String>) {
        let active = self
            .active_consensus
            .fetch_add(records.len() as i64, Ordering::Relaxed)
            + records.len() as i64;
        METRICS
            .active_dialing
            .with_label_values(&["consensus"])
            .set(active as f64);
        for record in records {
            let crawler = self.crawler.clone();
            let handler = self.on_consensus.clone();
            let cancel = self.cancel.clone();
            let active = self.active_consensus.clone();
            let wait = self.consensus.connection_timeout;
            tokio::spawn(async move {
                let crawler = tokio::select! {
                    () = cancel.cancelled() => None,
                    () = sleep(wait) => None,
                    c = crawler.wait() => Some(c.clone()),
                };
                if let Some(crawler) = crawler.filter(|_| !cancel.is_cancelled()) {
                    let result = match crawler.crawl(&record) {
                        Ok(rx) => tokio::select! {
                            () = cancel.cancelled() => None,
                            r = timeout(wait, rx) => Some(r),
                        },
                        Err(e) => {
                            tracing::debug!(error = %e, module = crate::MODULE_P2P, "failed to create consensus peer");
                            None
                        }
                    };
                    if let Some(r) = result {
                        let connected = match r {
                            Ok(Ok(CrawlOutcome::Success(status))) => {
                                handler(*status).await;
                                true
                            }
                            _ => false,
                        };
                        crawler.forget(&record);
                        let label = if connected { "success" } else { "failed" };
                        METRICS
                            .dialed_node_records
                            .with_label_values(&[label, "consensus"])
                            .inc();
                    }
                } else if !cancel.is_cancelled() {
                    tracing::error!(module = crate::MODULE_P2P, "consensus crawler not initialized");
                }
                let now = active.fetch_sub(1, Ordering::Relaxed) - 1;
                METRICS
                    .active_dialing
                    .with_label_values(&["consensus"])
                    .set(now as f64);
            });
        }
    }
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
