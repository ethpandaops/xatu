mod pending;
mod processor;
mod sources;
#[cfg(test)]
mod tests;

use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Result, bail};
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use super::{breaker::Breaker, client::Client, metrics::Metrics, removals::PoolTracker};
use crate::{config::ExecutionConfig, sentry::Sentry};

const COMPONENT: &str = "execution/mempool_watcher";

#[derive(Debug, Clone)]
pub(crate) struct PendingTxRecord {
    pub(crate) hash: String,
    pub(crate) first_seen: SystemTime,
    first_seen_at: Instant,
    pub(crate) tx_data: Option<Arc<Value>>,
    marked_for_pruning: bool,
}

struct QueueItem {
    record: PendingTxRecord,
    tx_data: Option<Arc<Value>>,
}

pub(crate) struct MempoolWatcher {
    sentry: Arc<Sentry>,
    client: Arc<Client>,
    config: Arc<ExecutionConfig>,
    metrics: Metrics,
    removed: Option<tokio::sync::Mutex<PoolTracker>>,
    pending: Mutex<HashMap<String, PendingTxRecord>>,
    processed: Mutex<HashMap<String, Instant>>,
    queue_tx: mpsc::Sender<QueueItem>,
    queue_rx: tokio::sync::Mutex<mpsc::Receiver<QueueItem>>,
    subscribed: AtomicBool,
    batch_running: AtomicBool,
    by_hash_breaker: Breaker,
    txpool_breaker: Breaker,
    pending_breaker: Breaker,
    cancel: CancellationToken,
    tasks: TaskTracker,
}

impl MempoolWatcher {
    pub(crate) fn new(
        sentry: Arc<Sentry>,
        client: Arc<Client>,
        config: Arc<ExecutionConfig>,
        metrics: Metrics,
        track_removed: bool,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        let (queue_tx, queue_rx) = mpsc::channel(config.queue_size.max(1) as usize);
        let breaker = |name| {
            Breaker::new(
                name,
                config.circuit_breaker_failure_threshold,
                config.circuit_breaker_reset_timeout,
                metrics.clone(),
            )
        };
        Arc::new(Self {
            sentry,
            removed: track_removed.then(|| tokio::sync::Mutex::new(PoolTracker::new(client.clone()))),
            client,
            by_hash_breaker: breaker("el-rpc-breaker"),
            txpool_breaker: breaker("el-single-rpc-breaker"),
            pending_breaker: breaker("el-pending-tx-breaker"),
            config,
            metrics,
            pending: Mutex::new(HashMap::new()),
            processed: Mutex::new(HashMap::new()),
            queue_tx,
            queue_rx: tokio::sync::Mutex::new(queue_rx),
            subscribed: AtomicBool::new(false),
            batch_running: AtomicBool::new(false),
            cancel,
            tasks: TaskTracker::new(),
        })
    }

    pub(crate) fn healthy(&self) -> bool {
        !self.config.websocket_enabled || self.subscribed.load(Ordering::Relaxed)
    }

    fn spawn<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.tasks.spawn(xatu_common::logging::in_task_context(fut));
    }

    pub(crate) fn start(self: &Arc<Self>) -> Result<()> {
        let c = &self.config;
        for (name, value) in [
            ("processingInterval", c.processing_interval),
            ("pruneDuration", c.prune_duration),
            ("fetchInterval", c.fetch_interval),
            ("processorWorkerCount", c.processor_worker_count),
            ("rpcBatchSize", c.rpc_batch_size),
            ("maxConcurrency", c.max_concurrency),
        ] {
            if value <= 0 {
                bail!("{name} must be positive, got {value}");
            }
        }
        if c.websocket_enabled {
            let me = self.clone();
            self.spawn(async move { me.run_subscription().await });
        }
        if c.tx_pool_content_enabled {
            let me = self.clone();
            self.spawn(async move { me.run_txpool_fetcher().await });
        }
        if c.eth_pending_txs_enabled {
            let me = self.clone();
            self.spawn(async move { me.run_pending_fetcher().await });
        }
        let me = self.clone();
        self.spawn(async move { me.run_summary_logger().await });
        let me = self.clone();
        self.spawn(async move { me.run_pending_pruner().await });
        self.start_processor();
        tracing::info!(
            module = "sentry",
            component = COMPONENT,
            "Started mempool watcher"
        );
        Ok(())
    }

    pub(crate) async fn stop(&self) {
        tracing::info!(
            module = "sentry",
            component = COMPONENT,
            "Stopping mempool watcher"
        );
        self.cancel.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }

    pub(super) async fn sleep(&self, d: Duration) -> bool {
        tokio::select! {
            () = self.cancel.cancelled() => false,
            () = tokio::time::sleep(d) => true,
        }
    }

    async fn run_summary_logger(self: Arc<Self>) {
        let every = Duration::from_mins(1);
        let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = t.tick() => {}
            }
            let (pending, marked) = {
                let pending = self.pending.lock();
                (
                    pending.len(),
                    pending.values().filter(|r| r.marked_for_pruning).count(),
                )
            };
            tracing::info!(
                module = "sentry",
                component = COMPONENT,
                pending_count = pending,
                marked_for_pruning = marked,
                queue_size = self.queue_len(),
                circuit_state = self.by_hash_breaker.state().as_str(),
                "Mempool watcher stats"
            );
        }
    }
}
