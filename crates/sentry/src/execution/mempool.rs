use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use alloy_primitives::B256;
use anyhow::{Result, anyhow, bail};
use futures::future::BoxFuture;
use serde_json::{Map, Value, value::RawValue};
use tokio::{sync::mpsc, task::JoinHandle};
use tokio_util::sync::CancellationToken;

use super::{
    breaker::{Breaker, State},
    client::Client,
    metrics::Metrics,
    removals::{PoolTracker, RemovedTx},
};
use crate::{config::ExecutionConfig, sse::Backoff};
use xatu_common::duration;

const COMPONENT: &str = "execution/mempool_watcher";
const SUB_NEW_PENDING: &str = "newPendingTransactions";
const TXPOOL_CONTENT: &str = "txpool_content";
const PENDING_TRANSACTIONS: &str = "eth_pendingTransactions";
const GET_TRANSACTION_BY_HASH: &str = "eth_getTransactionByHash";

#[derive(Debug, Clone)]
pub(crate) struct PendingTxRecord {
    pub(crate) hash: String,
    pub(crate) first_seen: SystemTime,
    first_seen_at: Instant,
    pub(crate) tx_data: Option<Arc<Value>>,
    marked_for_pruning: bool,
}

pub(crate) type ProcessCallback =
    Arc<dyn Fn(PendingTxRecord, Arc<Value>) -> BoxFuture<'static, Result<()>> + Send + Sync>;
pub(crate) type RemovedCallback = Arc<dyn Fn(Vec<RemovedTx>) -> BoxFuture<'static, ()> + Send + Sync>;

struct QueueItem {
    record: PendingTxRecord,
    tx_data: Option<Arc<Value>>,
}

pub(crate) struct MempoolWatcher {
    client: Arc<Client>,
    config: Arc<ExecutionConfig>,
    metrics: Metrics,
    process: ProcessCallback,
    removed: Option<(tokio::sync::Mutex<PoolTracker>, RemovedCallback)>,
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
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl MempoolWatcher {
    pub(crate) fn new(
        client: Arc<Client>,
        config: Arc<ExecutionConfig>,
        metrics: Metrics,
        process: ProcessCallback,
        removed: Option<RemovedCallback>,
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
            removed: removed.map(|cb| (tokio::sync::Mutex::new(PoolTracker::new(client.clone())), cb)),
            client,
            by_hash_breaker: breaker("el-rpc-breaker"),
            txpool_breaker: breaker("el-single-rpc-breaker"),
            pending_breaker: breaker("el-pending-tx-breaker"),
            config,
            metrics,
            process,
            pending: Mutex::new(HashMap::new()),
            processed: Mutex::new(HashMap::new()),
            queue_tx,
            queue_rx: tokio::sync::Mutex::new(queue_rx),
            subscribed: AtomicBool::new(false),
            batch_running: AtomicBool::new(false),
            cancel,
            tasks: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn healthy(&self) -> bool {
        !self.config.websocket_enabled || self.subscribed.load(Ordering::Relaxed)
    }

    fn spawn<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        lock(&self.tasks).push(tokio::spawn(fut));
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
        let tasks: Vec<_> = lock(&self.tasks).drain(..).collect();
        for t in tasks {
            let _ = t.await;
        }
    }

    fn set_subscribed(&self, subscribed: bool) {
        self.subscribed.store(subscribed, Ordering::Relaxed);
        self.metrics.set_websocket_connected(subscribed);
    }

    async fn sleep(&self, d: Duration) -> bool {
        tokio::select! {
            () = self.cancel.cancelled() => false,
            () = tokio::time::sleep(d) => true,
        }
    }

    async fn run_subscription(self: Arc<Self>) {
        let mut backoff = Backoff::new(Instant::now());
        loop {
            if self.cancel.is_cancelled() {
                tracing::error!(
                    module = "sentry",
                    component = COMPONENT,
                    error = "context canceled",
                    "websocket subscription permanently failed"
                );
                return;
            }
            let err = match self.subscribe_once(&mut backoff).await {
                Ok(()) => anyhow!("context canceled"),
                Err(e) => e,
            };
            if self.cancel.is_cancelled() {
                tracing::error!(module = "sentry", component = COMPONENT, error = %err, "websocket subscription permanently failed");
                return;
            }
            let Some(next) = backoff.next(Instant::now()) else {
                tracing::error!(module = "sentry", component = COMPONENT, error = %err, "websocket subscription permanently failed");
                return;
            };
            tracing::error!(
                module = "sentry",
                component = COMPONENT,
                error = %err,
                next_attempt = next.as_nanos() as u64,
                topic = SUB_NEW_PENDING,
                "websocket subscription failed, will retry"
            );
            if !self.sleep(next).await {
                tracing::error!(
                    module = "sentry",
                    component = COMPONENT,
                    error = "context canceled",
                    "websocket subscription permanently failed"
                );
                return;
            }
        }
    }

    async fn subscribe_once(&self, backoff: &mut Backoff) -> Result<()> {
        self.set_subscribed(false);
        let subscribed = tokio::select! {
            () = self.cancel.cancelled() => return Ok(()),
            r = self.client.subscribe(SUB_NEW_PENDING) => r,
        };
        let (ws, id, mut sub) = match subscribed {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to subscribe to newPendingTransactions");
                return Err(e);
            }
        };
        self.set_subscribed(true);
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            topic = SUB_NEW_PENDING,
            "Subscribed to newPendingTransactions"
        );
        *backoff = Backoff::new(Instant::now());
        loop {
            let item = tokio::select! {
                () = self.cancel.cancelled() => {
                    tracing::debug!(module = "sentry", component = COMPONENT, "subscription context canceled, stopping transaction processing");
                    self.set_subscribed(false);
                    if let Some(f) = ws.pubsub_frontend() {
                        let _ = f.unsubscribe(id);
                    }
                    return Ok(());
                }
                item = sub.recv() => item,
            };
            let error = match item {
                Ok(raw) => match serde_json::from_str::<String>(raw.get()) {
                    Ok(hash) => {
                        self.add_pending(hash, None, "ws_newPendingTransactions");
                        continue;
                    }
                    Err(e) => anyhow!(e),
                },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    anyhow!("subscription queue overflow")
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    anyhow!("websocket connection closed")
                }
            };
            tracing::error!(module = "sentry", component = COMPONENT, error = %error, "subscription error");
            self.set_subscribed(false);
            if let Some(f) = ws.pubsub_frontend() {
                let _ = f.unsubscribe(id);
            }
            bail!("{SUB_NEW_PENDING} subscription ended");
        }
    }

    async fn run_txpool_fetcher(self: Arc<Self>) {
        let every = Duration::from_secs(self.config.fetch_interval as u64);
        let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = t.tick() => {}
            }
            if let Err(e) = self.fetch_txpool().await {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to fetch and process txpool content");
            }
        }
    }

    async fn fetch_txpool(&self) -> Result<()> {
        let start = Instant::now();
        let raw: Box<RawValue> = self
            .txpool_breaker
            .execute(self.client.call(TXPOOL_CONTENT, ()))
            .await?;
        let response: Map<String, Value> = match serde_json::from_str::<Value>(raw.get())
            .map_err(|e| anyhow!("failed to unmarshal txpool_content response: {e}"))?
        {
            Value::Null => Map::new(),
            Value::Object(m) => m,
            other => bail!(
                "failed to unmarshal txpool_content response: expected an object, got {}",
                json_kind(&other)
            ),
        };
        let fetch_time = start.elapsed();
        let process_start = Instant::now();
        self.metrics
            .observe_rpc_duration(TXPOOL_CONTENT, fetch_time.as_secs_f64());
        if let Some((tracker, callback)) = &self.removed {
            let (removed, err) = tracker.lock().await.update(&response, SystemTime::now()).await;
            if let Some(e) = err {
                tracing::warn!(module = "sentry", component = COMPONENT, error = %e, "Failed to find transactions removed from the txpool");
            }
            if !removed.is_empty() {
                callback(removed).await;
            }
        }
        let mut total = 0usize;
        let mut duplicates = 0usize;
        let mut all = std::collections::HashSet::new();
        for section in ["pending", "queued"] {
            let Some(accounts) = response.get(section).and_then(Value::as_object) else {
                continue;
            };
            for account in accounts.values() {
                let Some(txs) = account.as_object() else {
                    continue;
                };
                for tx in txs.values() {
                    total += 1;
                    let Ok(hash) = tx_hash(tx) else {
                        continue;
                    };
                    all.insert(hash.to_string());
                    if self.is_processed(hash) {
                        duplicates += 1;
                        continue;
                    }
                    self.add_pending(hash.to_string(), Some(Arc::new(tx.clone())), "rpc_txpool_content");
                }
            }
        }
        let to_remove: Vec<String> = lock(&self.pending)
            .iter()
            .filter(|(hash, r)| r.marked_for_pruning && !all.contains(*hash))
            .map(|(hash, _)| hash.clone())
            .collect();
        if !to_remove.is_empty() {
            for hash in &to_remove {
                self.mark_processed(hash);
            }
            let mut pending = lock(&self.pending);
            for hash in &to_remove {
                pending.remove(hash);
            }
            drop(pending);
            self.metrics.add_outcome("pruned", to_remove.len());
        }
        let process_time = process_start.elapsed();
        let total_time = start.elapsed();
        self.metrics.observe_batch_duration(process_time.as_secs_f64());
        let pending = lock(&self.pending).len();
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            pending_txs = pending,
            txpool_txs = total,
            new_with_data = 0,
            updated_with_data = 0,
            duplicate_txs = duplicates,
            removed_pruned_txs = to_remove.len(),
            fetch_time = %duration::format(fetch_time),
            process_time = %duration::format(process_time),
            total_time = %duration::format(total_time),
            "[txpool_content] Processed mempool transactions"
        );
        Ok(())
    }

    async fn run_pending_fetcher(self: Arc<Self>) {
        let every = Duration::from_secs(self.config.fetch_interval as u64) / 3;
        let jitter = every.mul_f64(0.1 + rand::random::<f64>() * 0.8);
        if !self.sleep(jitter).await {
            return;
        }
        let mut t = tokio::time::interval_at(
            tokio::time::Instant::now() + every,
            every.max(Duration::from_nanos(1)),
        );
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = t.tick() => {}
            }
            if let Err(e) = self.fetch_pending().await {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to fetch and process pending transactions");
            }
        }
    }

    async fn fetch_pending(&self) -> Result<()> {
        let start = Instant::now();
        let transactions: Vec<Value> = self
            .pending_breaker
            .execute(async {
                let raw: Box<RawValue> = self.client.call(PENDING_TRANSACTIONS, ()).await?;
                match serde_json::from_str::<Value>(raw.get())? {
                    Value::Null => Ok(Vec::new()),
                    Value::Array(a) => Ok(a),
                    other => Err(anyhow!(
                        "expected an array of transactions, got {}",
                        json_kind(&other)
                    )),
                }
            })
            .await?;
        let fetch_time = start.elapsed();
        self.metrics
            .observe_rpc_duration(PENDING_TRANSACTIONS, fetch_time.as_secs_f64());
        if transactions.is_empty() {
            return Ok(());
        }
        let process_start = Instant::now();
        let (mut processed, mut duplicates) = (0usize, 0usize);
        let mut all = std::collections::HashSet::new();
        for tx in &transactions {
            let hash = match tx_hash(tx) {
                Ok(hash) => hash.to_string(),
                Err(e) => {
                    tracing::debug!(
                        module = "sentry",
                        component = COMPONENT,
                        error = %e,
                        "Failed to parse transaction data from eth_pendingTransactions"
                    );
                    continue;
                }
            };
            all.insert(hash.clone());
            if self.is_processed(&hash) {
                duplicates += 1;
                continue;
            }
            processed += 1;
            self.add_pending(hash, Some(Arc::new(tx.clone())), "rpc_eth_pendingTransactions");
        }
        let to_clear: Vec<String> = lock(&self.pending)
            .iter()
            .filter(|(hash, r)| r.marked_for_pruning && all.contains(*hash))
            .map(|(hash, _)| hash.clone())
            .collect();
        if !to_clear.is_empty() {
            for hash in &to_clear {
                tracing::debug!(module = "sentry", component = COMPONENT, tx_hash = %hash, "Transaction previously marked for pruning was found in eth_pendingTransactions, clearing flag");
            }
            let mut pending = lock(&self.pending);
            for hash in &to_clear {
                if let Some(r) = pending.get_mut(hash) {
                    r.marked_for_pruning = false;
                }
            }
        }
        let process_time = process_start.elapsed();
        self.metrics.observe_batch_duration(process_time.as_secs_f64());
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            total_txs = transactions.len(),
            processed_txs = processed,
            duplicate_txs = duplicates,
            new_txs = processed,
            fetch_time = %duration::format(fetch_time),
            process_time = %duration::format(process_time),
            total_time = %duration::format(start.elapsed()),
            "[eth_pendingTransactions] Processed mempool transactions"
        );
        Ok(())
    }

    fn start_processor(self: &Arc<Self>) {
        for worker in 0..(self.config.processor_worker_count / 2).max(1) {
            let me = self.clone();
            self.spawn(async move { me.run_worker(worker).await });
        }
        let me = self.clone();
        self.spawn(async move {
            let every = Duration::from_millis(me.config.processing_interval as u64);
            let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            loop {
                tokio::select! {
                    () = me.cancel.cancelled() => return,
                    _ = t.tick() => {}
                }
                if me.batch_running.swap(true, Ordering::AcqRel) {
                    continue;
                }
                let batch = me.clone();
                tokio::spawn(async move {
                    batch.process_batch().await;
                    batch.batch_running.store(false, Ordering::Release);
                });
            }
        });
        let me = self.clone();
        self.spawn(async move {
            let every = Duration::from_secs(me.config.prune_duration as u64);
            let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
            loop {
                tokio::select! {
                    () = me.cancel.cancelled() => return,
                    _ = t.tick() => {}
                }
                let pruned = me.prune_processed();
                if pruned > 0 {
                    tracing::debug!(
                        module = "sentry",
                        component = COMPONENT,
                        pruned_count = pruned,
                        "Pruned processed transactions cache"
                    );
                }
            }
        });
    }

    async fn run_worker(self: Arc<Self>, worker: i64) {
        loop {
            let item = {
                let mut rx = tokio::select! {
                    () = self.cancel.cancelled() => return,
                    rx = self.queue_rx.lock() => rx,
                };
                tokio::select! {
                    () = self.cancel.cancelled() => return,
                    item = rx.recv() => item,
                }
            };
            let Some(item) = item else {
                return;
            };
            self.metrics.set_queue_size(self.queue_len());
            match item.tx_data {
                Some(data) => {
                    let hash = item.record.hash.clone();
                    match (self.process)(item.record, data).await {
                        Err(e) => {
                            tracing::error!(module = "sentry", component = COMPONENT, error = %e, tx_hash = %hash, worker, "Failed to process transaction with data");
                            self.metrics.add_outcome("error", 1);
                        }
                        Ok(()) => self.metrics.add_outcome("success", 1),
                    }
                    self.mark_processed(&hash);
                    lock(&self.pending).remove(&hash);
                }
                None => {
                    lock(&self.pending)
                        .entry(item.record.hash.clone())
                        .or_insert(item.record);
                }
            }
        }
    }

    async fn process_batch(self: &Arc<Self>) {
        let start = Instant::now();
        let without_data: HashMap<String, PendingTxRecord> = {
            let pending = lock(&self.pending);
            pending
                .iter()
                .filter(|(hash, r)| r.tx_data.is_none() && !self.is_processed(hash))
                .map(|(h, r)| (h.clone(), r.clone()))
                .collect()
        };
        if without_data.is_empty() {
            return;
        }
        let hashes: Vec<String> = without_data.keys().cloned().collect();
        let batches: Vec<Vec<String>> = hashes
            .chunks(self.config.rpc_batch_size as usize)
            .map(<[String]>::to_vec)
            .collect();
        let concurrency = match self.by_hash_breaker.state() {
            State::HalfOpen => {
                tracing::debug!(
                    module = "sentry",
                    component = COMPONENT,
                    "circuit breaker in half-open state, reducing batch concurrency to 1"
                );
                1
            }
            State::Open => {
                tracing::debug!(
                    module = "sentry",
                    component = COMPONENT,
                    "circuit breaker in open state, skipping batch processing"
                );
                return;
            }
            State::Closed => self.config.max_concurrency as usize,
        };
        let without_data = Arc::new(without_data);
        let semaphore = Arc::new(tokio::sync::Semaphore::new(concurrency));
        let mut running = Vec::with_capacity(batches.len());
        for (index, batch) in batches.into_iter().enumerate() {
            let Ok(permit) = semaphore.clone().acquire_owned().await else {
                break;
            };
            let me = self.clone();
            let records = without_data.clone();
            running.push(tokio::spawn(async move {
                me.fetch_batch(index, batch, &records).await;
                drop(permit);
            }));
        }
        for r in running {
            let _ = r.await;
        }
        self.metrics.observe_batch_duration(start.elapsed().as_secs_f64());
    }

    async fn fetch_batch(
        &self,
        index: usize,
        hashes: Vec<String>,
        records: &HashMap<String, PendingTxRecord>,
    ) {
        let request_start = Instant::now();
        let params: Vec<(&str,)> = hashes.iter().map(|h| (h.as_str(),)).collect();
        let results = self
            .by_hash_breaker
            .execute(self.client.batch(GET_TRANSACTION_BY_HASH, &params))
            .await;
        self.metrics
            .observe_rpc_duration(GET_TRANSACTION_BY_HASH, request_start.elapsed().as_secs_f64());
        let results = match results {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, batch = index, "Batch transaction fetch failed");
                self.metrics.add_outcome("batch_error", hashes.len());
                return;
            }
        };
        for (i, hash) in hashes.iter().enumerate() {
            let Some(Ok(raw)) = results.get(i) else {
                self.metrics.add_outcome("skipped", 1);
                continue;
            };
            if raw.get().is_empty() {
                self.metrics.add_outcome("skipped", 1);
                continue;
            }
            if raw.get() == "null" {
                self.metrics.add_outcome("null", 1);
                if let Some(r) = lock(&self.pending).get_mut(hash) {
                    r.marked_for_pruning = true;
                }
                self.mark_processed(hash);
                lock(&self.pending).remove(hash);
                continue;
            }
            let Some(record) = records.get(hash) else {
                self.metrics.add_outcome("skipped", 1);
                continue;
            };
            let data = Arc::new(serde_json::from_str::<Value>(raw.get()).unwrap_or(Value::Null));
            let mut record = record.clone();
            record.tx_data = Some(data.clone());
            match (self.process)(record, data).await {
                Err(e) => {
                    tracing::error!(module = "sentry", component = COMPONENT, error = %e, tx_hash = %hash, "Failed to process transaction");
                    self.metrics.add_outcome("error", 1);
                }
                Ok(()) => self.metrics.add_outcome("success", 1),
            }
            self.mark_processed(hash);
            lock(&self.pending).remove(hash);
        }
    }

    fn queue_len(&self) -> usize {
        self.queue_tx.max_capacity() - self.queue_tx.capacity()
    }

    fn is_processed(&self, hash: &str) -> bool {
        lock(&self.processed).contains_key(hash)
    }

    fn mark_processed(&self, hash: &str) {
        let size = {
            let mut processed = lock(&self.processed);
            processed.insert(hash.to_string(), Instant::now());
            processed.len()
        };
        self.metrics.set_processed_cache_size(size);
        self.metrics.set_queue_size(self.queue_len());
    }

    fn prune_processed(&self) -> usize {
        let ttl = Duration::from_secs(self.config.prune_duration as u64);
        let mut processed = lock(&self.processed);
        let before = processed.len();
        processed.retain(|_, at| at.elapsed() <= ttl);
        let pruned = before - processed.len();
        if pruned > 0 {
            self.metrics.set_processed_cache_size(processed.len());
        }
        pruned
    }

    fn add_pending(&self, hash: String, tx_data: Option<Arc<Value>>, source: &str) {
        let hash = if hash.len() >= 2 && !hash.starts_with("0x") {
            format!("0x{hash}")
        } else {
            hash
        };
        if self.is_processed(&hash) {
            return;
        }
        let record = {
            let mut pending = lock(&self.pending);
            if let Some(record) = pending.get_mut(&hash) {
                if record.marked_for_pruning {
                    record.marked_for_pruning = false;
                    tracing::debug!(module = "sentry", component = COMPONENT, tx_hash = %hash, source, "Cleared pruning mark for transaction still active in the network");
                }
                if record.tx_data.is_some() || tx_data.is_none() {
                    return;
                }
                record.tx_data.clone_from(&tx_data);
                record.clone()
            } else {
                let record = PendingTxRecord {
                    hash: hash.clone(),
                    first_seen: SystemTime::now(),
                    first_seen_at: Instant::now(),
                    tx_data: tx_data.clone(),
                    marked_for_pruning: false,
                };
                pending.insert(hash.clone(), record.clone());
                self.metrics.add_received(1);
                self.metrics.add_by_source(source, 1);
                self.metrics.set_pending(pending.len());
                record
            }
        };
        if self.is_processed(&record.hash) {
            return;
        }
        match self.queue_tx.try_send(QueueItem { record, tx_data }) {
            Ok(()) => {
                self.metrics.set_queue_size(self.queue_len());
                self.metrics.add_queue_throughput(1);
            }
            Err(_) => self.metrics.add_queue_rejections(1),
        }
    }

    async fn run_pending_pruner(self: Arc<Self>) {
        let every = Duration::from_secs(self.config.prune_duration as u64) / 2;
        let mut t = tokio::time::interval_at(
            tokio::time::Instant::now() + every,
            every.max(Duration::from_nanos(1)),
        );
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = t.tick() => {}
            }
            self.prune_pending();
        }
    }

    fn prune_pending(&self) {
        let ttl = Duration::from_secs(self.config.prune_duration as u64);
        let mut pending = lock(&self.pending);
        let expired: Vec<String> = pending
            .iter()
            .filter(|(_, r)| r.first_seen_at.elapsed() > ttl)
            .map(|(h, _)| h.clone())
            .collect();
        for hash in &expired {
            pending.remove(hash);
            self.metrics.add_outcome("expired", 1);
            self.metrics.set_pending(pending.len());
        }
        if !expired.is_empty() {
            tracing::info!(
                module = "sentry",
                component = COMPONENT,
                pruned_count = expired.len(),
                "Pruned old pending transactions"
            );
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
                let pending = lock(&self.pending);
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

fn tx_hash(tx: &Value) -> Result<&str> {
    let Value::Object(fields) = tx else {
        bail!("expected a transaction object, got {}", json_kind(tx));
    };
    match fields.get("hash") {
        None | Some(Value::Null) => bail!("transaction has no hash"),
        Some(Value::String(hash)) if hash.parse::<B256>().is_ok() => Ok(hash),
        Some(Value::String(hash)) => bail!("invalid transaction hash {hash:?}"),
        Some(other) => bail!("expected a string transaction hash, got {}", json_kind(other)),
    }
}

fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn hash(n: u8) -> String {
        format!("0x{}", hex::encode(B256::with_last_byte(n)))
    }

    fn malformed() -> Vec<Value> {
        vec![
            json!(null),
            json!(7),
            json!({}),
            json!({"hash": null}),
            json!({"hash": ""}),
            json!({"hash": "0x01"}),
            json!({"hash": 5}),
        ]
    }

    fn valid(n: u8) -> Value {
        json!({"hash": hash(n), "nonce": format!("0x{n}")})
    }

    fn pending_transactions() -> Value {
        let mut txs = malformed();
        txs.extend([valid(1), valid(2)]);
        Value::Array(txs)
    }

    fn txpool_content() -> Value {
        let account = |txs: Vec<Value>| -> Value {
            Value::Object(
                txs.into_iter()
                    .enumerate()
                    .map(|(nonce, tx)| (nonce.to_string(), tx))
                    .collect(),
            )
        };
        let mut pending = malformed();
        let mut queued = pending.split_off(4);
        pending.push(valid(3));
        queued.push(valid(4));
        json!({
            "pending": {"0xaa": account(pending)},
            "queued": {"0xbb": account(queued)},
        })
    }

    async fn rpc(axum::Json(req): axum::Json<Value>) -> axum::Json<Value> {
        let result = match req["method"].as_str() {
            Some(PENDING_TRANSACTIONS) => pending_transactions(),
            Some(TXPOOL_CONTENT) => txpool_content(),
            other => panic!("unexpected method {other:?}"),
        };
        axum::Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": result}))
    }

    async fn watcher(network: &str) -> Arc<MempoolWatcher> {
        watcher_with(
            network,
            ExecutionConfig::default(),
            Arc::new(|_, _| Box::pin(async { Ok(()) })),
        )
        .await
    }

    async fn watcher_with(
        network: &str,
        config: ExecutionConfig,
        process: ProcessCallback,
    ) -> Arc<MempoolWatcher> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, axum::Router::new().route("/", axum::routing::post(rpc))).await
        });
        let config = Arc::new(ExecutionConfig {
            rpc_address: format!("http://{addr}"),
            ..config
        });
        let cancel = CancellationToken::new();
        let client = Client::new(config.clone(), cancel.clone()).await.unwrap();
        MempoolWatcher::new(client, config, Metrics::new(network), process, None, cancel)
    }

    async fn processing_watcher(
        network: &str,
        workers: i64,
    ) -> (Arc<MempoolWatcher>, mpsc::UnboundedReceiver<String>) {
        let (processed, rx) = mpsc::unbounded_channel();
        let process: ProcessCallback = Arc::new(move |record, _| {
            let _ = processed.send(record.hash);
            Box::pin(async { Ok(()) })
        });
        let config = ExecutionConfig {
            tx_pool_content_enabled: false,
            processor_worker_count: workers,
            ..Default::default()
        };
        let watcher = watcher_with(network, config, process).await;
        watcher.start().unwrap();
        (watcher, rx)
    }

    async fn next_processed(rx: &mut mpsc::UnboundedReceiver<String>) -> Option<String> {
        tokio::time::timeout(Duration::from_secs(10), rx.recv())
            .await
            .ok()
            .flatten()
    }

    fn pending(watcher: &Arc<MempoolWatcher>) -> Vec<(String, Value)> {
        let mut pending: Vec<(String, Value)> = lock(&watcher.pending)
            .iter()
            .map(|(h, r)| (h.clone(), r.tx_data.as_deref().cloned().unwrap()))
            .collect();
        pending.sort_by(|a, b| a.0.cmp(&b.0));
        pending
    }

    fn counters(network: &str) -> Vec<String> {
        let label = format!("network_id=\"{network}\"");
        xatu_common::metrics::gather_text()
            .lines()
            .filter(|l| {
                (l.starts_with("execution_tx_watcher_received_total")
                    || l.starts_with("execution_tx_by_source_total"))
                    && l.contains(&label)
            })
            .map(str::to_string)
            .collect()
    }

    #[tokio::test]
    async fn malformed_pending_transactions_are_skipped() {
        let network = "mempool-malformed-pending";
        let watcher = watcher(network).await;

        watcher.fetch_pending().await.unwrap();

        assert_eq!(pending(&watcher), [(hash(1), valid(1)), (hash(2), valid(2))]);
        assert_eq!(watcher.queue_len(), 2);
        assert_eq!(
            counters(network),
            [
                format!(
                    "execution_tx_by_source_total{{network_id=\"{network}\",source=\"rpc_eth_pendingTransactions\"}} 2"
                ),
                format!("execution_tx_watcher_received_total{{network_id=\"{network}\"}} 2"),
            ]
        );
    }

    #[tokio::test]
    async fn a_single_configured_worker_processes_transactions() {
        let (watcher, mut processed) = processing_watcher("mempool-one-worker", 1).await;

        watcher.add_pending(hash(1), Some(Arc::new(valid(1))), "rpc_txpool_content");

        assert_eq!(next_processed(&mut processed).await, Some(hash(1)));
        watcher.stop().await;
    }

    #[tokio::test]
    async fn data_found_after_the_hash_is_processed() {
        let (watcher, mut processed) = processing_watcher("mempool-data-after-hash", 40).await;

        watcher.add_pending(hash(3), None, "ws_newPendingTransactions");
        watcher.fetch_txpool().await.unwrap();

        let mut seen = vec![
            next_processed(&mut processed).await,
            next_processed(&mut processed).await,
        ];
        seen.sort();
        assert_eq!(seen, [Some(hash(3)), Some(hash(4))]);
        watcher.stop().await;
    }

    #[tokio::test]
    async fn malformed_txpool_transactions_are_skipped() {
        let network = "mempool-malformed-txpool";
        let watcher = watcher(network).await;

        watcher.fetch_txpool().await.unwrap();

        assert_eq!(pending(&watcher), [(hash(3), valid(3)), (hash(4), valid(4))]);
        assert_eq!(watcher.queue_len(), 2);
        assert_eq!(
            counters(network),
            [
                format!(
                    "execution_tx_by_source_total{{network_id=\"{network}\",source=\"rpc_txpool_content\"}} 2"
                ),
                format!("execution_tx_watcher_received_total{{network_id=\"{network}\"}} 2"),
            ]
        );
    }
}
