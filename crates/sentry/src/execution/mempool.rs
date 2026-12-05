use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use alloy_primitives::B256;
use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde_json::{Map, Value, value::RawValue};
use tokio::{sync::mpsc, task::JoinSet};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use super::{
    breaker::{Breaker, State},
    client::Client,
    metrics::Metrics,
    removals::PoolTracker,
};
use crate::{config::ExecutionConfig, sentry::Sentry, sse::Backoff};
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
        let mut backoff = Backoff::new(tokio::time::Instant::now().into_std());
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
            let Some(next) = backoff.next(tokio::time::Instant::now().into_std()) else {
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
                    self.client.lost_connection();
                    anyhow!("websocket connection closed")
                }
            };
            tracing::error!(module = "sentry", component = COMPONENT, error = %error, "subscription error");
            self.set_subscribed(false);
            if let Some(f) = ws.pubsub_frontend() {
                let _ = f.unsubscribe(id);
            }
            *backoff = Backoff::new(tokio::time::Instant::now().into_std());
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
        if let Some(tracker) = &self.removed {
            let (removed, err) = tracker.lock().await.update(&response, SystemTime::now()).await;
            if let Some(e) = err {
                tracing::warn!(module = "sentry", component = COMPONENT, error = %e, "Failed to find transactions removed from the txpool");
            }
            if !removed.is_empty() {
                super::process_removed(&self.sentry, removed).await;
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
                    self.add_pending_when_queue_has_room(
                        hash.to_string(),
                        Arc::new(tx.clone()),
                        "rpc_txpool_content",
                    )
                    .await;
                }
            }
        }
        let to_remove: Vec<String> = self
            .pending
            .lock()
            .iter()
            .filter(|(hash, r)| r.marked_for_pruning && !all.contains(*hash))
            .map(|(hash, _)| hash.clone())
            .collect();
        if !to_remove.is_empty() {
            for hash in &to_remove {
                self.mark_processed(hash);
            }
            let mut pending = self.pending.lock();
            for hash in &to_remove {
                pending.remove(hash);
            }
            drop(pending);
            self.metrics.add_outcome("pruned", to_remove.len());
        }
        let process_time = process_start.elapsed();
        let total_time = start.elapsed();
        self.metrics.observe_batch_duration(process_time.as_secs_f64());
        let pending = self.pending.lock().len();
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
            self.add_pending_when_queue_has_room(hash, Arc::new(tx.clone()), "rpc_eth_pendingTransactions")
                .await;
        }
        let to_clear: Vec<String> = self
            .pending
            .lock()
            .iter()
            .filter(|(hash, r)| r.marked_for_pruning && all.contains(*hash))
            .map(|(hash, _)| hash.clone())
            .collect();
        if !to_clear.is_empty() {
            for hash in &to_clear {
                tracing::debug!(module = "sentry", component = COMPONENT, tx_hash = %hash, "Transaction previously marked for pruning was found in eth_pendingTransactions, clearing flag");
            }
            let mut pending = self.pending.lock();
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
                me.spawn(async move {
                    tokio::select! {
                        () = batch.cancel.cancelled() => {}
                        () = batch.process_batch() => {}
                    }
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
                    if !self.mark_processed(&hash) {
                        continue;
                    }
                    match super::process_mempool_transaction(&self.sentry, &self.client, &item.record, &data)
                        .await
                    {
                        Err(e) => {
                            tracing::error!(module = "sentry", component = COMPONENT, error = %e, tx_hash = %hash, worker, "Failed to process transaction with data");
                            self.metrics.add_outcome("error", 1);
                        }
                        Ok(()) => self.metrics.add_outcome("success", 1),
                    }
                    self.pending.lock().remove(&hash);
                }
                None => {
                    self.pending
                        .lock()
                        .entry(item.record.hash.clone())
                        .or_insert(item.record);
                }
            }
        }
    }

    async fn process_batch(self: &Arc<Self>) {
        let start = Instant::now();
        let without_data: HashMap<String, PendingTxRecord> = {
            let pending = self.pending.lock();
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
        let mut running = JoinSet::new();
        for (index, batch) in batches.into_iter().enumerate() {
            let Ok(permit) = semaphore.clone().acquire_owned().await else {
                break;
            };
            let me = self.clone();
            let records = without_data.clone();
            running.spawn(xatu_common::logging::in_task_context(async move {
                me.fetch_batch(index, batch, &records).await;
                drop(permit);
            }));
        }
        while running.join_next().await.is_some() {}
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
                if let Some(r) = self.pending.lock().get_mut(hash) {
                    r.marked_for_pruning = true;
                }
                self.mark_processed(hash);
                self.pending.lock().remove(hash);
                continue;
            }
            let Some(record) = records.get(hash) else {
                self.metrics.add_outcome("skipped", 1);
                continue;
            };
            if !self.mark_processed(hash) {
                continue;
            }
            let data = Arc::new(serde_json::from_str::<Value>(raw.get()).unwrap_or(Value::Null));
            let mut record = record.clone();
            record.tx_data = Some(data.clone());
            match super::process_mempool_transaction(&self.sentry, &self.client, &record, &data).await {
                Err(e) => {
                    tracing::error!(module = "sentry", component = COMPONENT, error = %e, tx_hash = %hash, "Failed to process transaction");
                    self.metrics.add_outcome("error", 1);
                }
                Ok(()) => self.metrics.add_outcome("success", 1),
            }
            self.pending.lock().remove(hash);
        }
    }

    fn queue_len(&self) -> usize {
        self.queue_tx.max_capacity() - self.queue_tx.capacity()
    }

    fn is_processed(&self, hash: &str) -> bool {
        self.processed.lock().contains_key(hash)
    }

    fn mark_processed(&self, hash: &str) -> bool {
        let (first, size) = {
            let mut processed = self.processed.lock();
            let first = processed.insert(hash.to_string(), Instant::now()).is_none();
            (first, processed.len())
        };
        self.metrics.set_processed_cache_size(size);
        self.metrics.set_queue_size(self.queue_len());
        first
    }

    fn prune_processed(&self) -> usize {
        let ttl = Duration::from_secs(self.config.prune_duration as u64);
        let mut processed = self.processed.lock();
        let before = processed.len();
        processed.retain(|_, at| at.elapsed() <= ttl);
        let pruned = before - processed.len();
        if pruned > 0 {
            self.metrics.set_processed_cache_size(processed.len());
        }
        pruned
    }

    fn add_pending(&self, hash: String, tx_data: Option<Arc<Value>>, source: &str) {
        let Some(item) = self.track_pending(hash, tx_data, source) else {
            return;
        };
        match self.queue_tx.try_send(item) {
            Ok(()) => self.count_queued(),
            Err(_) => self.metrics.add_queue_rejections(1),
        }
    }

    async fn add_pending_when_queue_has_room(&self, hash: String, tx_data: Arc<Value>, source: &str) {
        let Some(item) = self.track_pending(hash, Some(tx_data), source) else {
            return;
        };
        tokio::select! {
            () = self.cancel.cancelled() => {}
            sent = self.queue_tx.send(item) => if sent.is_ok() {
                self.count_queued();
            },
        }
    }

    fn count_queued(&self) {
        self.metrics.set_queue_size(self.queue_len());
        self.metrics.add_queue_throughput(1);
    }

    fn track_pending(&self, hash: String, tx_data: Option<Arc<Value>>, source: &str) -> Option<QueueItem> {
        let hash = if hash.len() >= 2 && !hash.starts_with("0x") {
            format!("0x{hash}")
        } else {
            hash
        };
        if self.is_processed(&hash) {
            return None;
        }
        let record = {
            let mut pending = self.pending.lock();
            if let Some(record) = pending.get_mut(&hash) {
                if record.marked_for_pruning {
                    record.marked_for_pruning = false;
                    tracing::debug!(module = "sentry", component = COMPONENT, tx_hash = %hash, source, "Cleared pruning mark for transaction still active in the network");
                }
                if record.tx_data.is_some() || tx_data.is_none() {
                    return None;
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
            return None;
        }
        Some(QueueItem { record, tx_data })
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
        let mut pending = self.pending.lock();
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
        watcher_with(network, ExecutionConfig::default()).await
    }

    async fn watcher_with(network: &str, config: ExecutionConfig) -> Arc<MempoolWatcher> {
        let ethereum = crate::config::EthereumConfig {
            beacon_node_address: "http://127.0.0.1:1".to_string(),
            ..Default::default()
        };
        let (beacon, _) = crate::beacon::BeaconNode::new(&ethereum, false, false).unwrap();
        let sentry = Sentry::new(
            crate::config::Config::default(),
            String::new(),
            beacon,
            Vec::new(),
        );
        let rpc = axum::Router::new().route("/", axum::routing::post(rpc));
        watcher_on(network, config, rpc, sentry).await
    }

    async fn watcher_on(
        network: &str,
        config: ExecutionConfig,
        rpc: axum::Router,
        sentry: Arc<Sentry>,
    ) -> Arc<MempoolWatcher> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, rpc).await });
        let config = Arc::new(ExecutionConfig {
            rpc_address: format!("http://{addr}"),
            ..config
        });
        let cancel = CancellationToken::new();
        let client = Client::new(config.clone(), cancel.clone()).await.unwrap();
        MempoolWatcher::new(sentry, client, config, Metrics::new(network), false, cancel)
    }

    struct Emitted(mpsc::UnboundedSender<String>);

    #[async_trait::async_trait]
    impl xatu_common::output::Sink for Emitted {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "emitted"
        }
        fn name(&self) -> &'static str {
            "emitted"
        }
        async fn handle_new_decorated_events(&self, events: Vec<xatu_common::output::Event>) -> Result<()> {
            for event in events {
                if let Some(xatu_proto::xatu::decorated_event::Data::MempoolTransactionV2(raw)) = &event.data
                {
                    let _ = self.0.send(raw.clone());
                }
            }
            Ok(())
        }
    }

    async fn emitting_watcher(
        network: &str,
        config: ExecutionConfig,
        rpc: axum::Router,
    ) -> (Arc<MempoolWatcher>, mpsc::UnboundedReceiver<String>) {
        let genesis_time = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 1000;
        let ethereum = crate::config::EthereumConfig {
            beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
            ..Default::default()
        };
        let (beacon, _) = crate::beacon::BeaconNode::new(&ethereum, false, false).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let (emitted, rx) = mpsc::unbounded_channel();
        let sentry = Sentry::new(
            crate::config::Config {
                ethereum,
                ..Default::default()
            },
            String::new(),
            beacon,
            vec![Arc::new(Emitted(emitted))],
        );
        (watcher_on(network, config, rpc, sentry).await, rx)
    }

    struct Tx {
        hash: String,
        data: Value,
        raw: String,
    }

    fn transactions() -> Vec<Tx> {
        let cases: Vec<Value> =
            serde_json::from_str(include_str!("testdata/mempool_transactions.json")).unwrap();
        cases
            .into_iter()
            .map(|c| Tx {
                hash: c["input"]["hash"].as_str().unwrap().to_string(),
                raw: c["raw"].as_str().unwrap().to_string(),
                data: c["input"].clone(),
            })
            .collect()
    }

    async fn within<F: Future>(fut: F) -> F::Output {
        tokio::time::timeout(Duration::from_secs(10), fut)
            .await
            .expect("timed out")
    }

    fn drain(emitted: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
        std::iter::from_fn(|| emitted.try_recv().ok()).collect()
    }

    struct HeldRpc {
        txs: HashMap<String, Value>,
        requested: mpsc::UnboundedSender<()>,
        release: tokio::sync::Semaphore,
    }

    impl HeldRpc {
        fn router(txs: &[&Tx]) -> (Arc<Self>, axum::Router, mpsc::UnboundedReceiver<()>) {
            let (requested, rx) = mpsc::unbounded_channel();
            let rpc = Arc::new(Self {
                txs: txs.iter().map(|t| (t.hash.clone(), t.data.clone())).collect(),
                requested,
                release: tokio::sync::Semaphore::new(0),
            });
            let router = axum::Router::new()
                .route("/", axum::routing::post(Self::handle))
                .with_state(rpc.clone());
            (rpc, router, rx)
        }

        async fn handle(
            axum::extract::State(rpc): axum::extract::State<Arc<Self>>,
            axum::Json(req): axum::Json<Value>,
        ) -> axum::Json<Value> {
            let Value::Array(calls) = req else {
                panic!("expected a batch request, got {req}");
            };
            rpc.requested.send(()).unwrap();
            rpc.release.acquire().await.unwrap().forget();
            let results = calls
                .iter()
                .map(|call| {
                    assert_eq!(call["method"], GET_TRANSACTION_BY_HASH);
                    let tx = call["params"][0]
                        .as_str()
                        .and_then(|h| rpc.txs.get(h))
                        .cloned()
                        .unwrap_or(Value::Null);
                    json!({"jsonrpc": "2.0", "id": call["id"], "result": tx})
                })
                .collect();
            axum::Json(Value::Array(results))
        }
    }

    fn manually_batched() -> ExecutionConfig {
        ExecutionConfig {
            tx_pool_content_enabled: false,
            processor_worker_count: 1,
            processing_interval: 3_600_000,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn data_arriving_while_its_hash_is_fetched_is_emitted_once() {
        let txs = transactions();
        let tx = &txs[0];
        let (rpc, router, mut requested) = HeldRpc::router(&[tx]);
        let (watcher, mut emitted) =
            emitting_watcher("mempool-data-during-fetch", manually_batched(), router).await;
        watcher.start().unwrap();

        watcher.add_pending(tx.hash.clone(), None, "ws_newPendingTransactions");
        let batch = tokio::spawn({
            let watcher = watcher.clone();
            async move { watcher.process_batch().await }
        });
        within(requested.recv()).await;
        watcher.add_pending(
            tx.hash.clone(),
            Some(Arc::new(tx.data.clone())),
            "rpc_txpool_content",
        );
        let first = within(emitted.recv()).await;
        rpc.release.add_permits(1);
        within(batch).await.unwrap();

        let mut all: Vec<String> = first.into_iter().collect();
        all.extend(drain(&mut emitted));
        assert_eq!(all, [tx.raw.as_str()]);
        watcher.stop().await;
    }

    #[tokio::test]
    async fn data_queued_while_its_hash_is_fetched_is_emitted_once() {
        let txs = transactions();
        let (tx, later) = (&txs[0], &txs[1]);
        let (rpc, router, mut requested) = HeldRpc::router(&[tx]);
        let (watcher, mut emitted) =
            emitting_watcher("mempool-data-queued-during-fetch", manually_batched(), router).await;

        watcher.add_pending(tx.hash.clone(), None, "ws_newPendingTransactions");
        let batch = tokio::spawn({
            let watcher = watcher.clone();
            async move { watcher.process_batch().await }
        });
        within(requested.recv()).await;
        watcher.add_pending(
            tx.hash.clone(),
            Some(Arc::new(tx.data.clone())),
            "rpc_txpool_content",
        );
        rpc.release.add_permits(1);
        within(batch).await.unwrap();
        watcher.start().unwrap();
        watcher.add_pending(
            later.hash.clone(),
            Some(Arc::new(later.data.clone())),
            "rpc_txpool_content",
        );

        let mut all = vec![within(emitted.recv()).await.unwrap()];
        while all.last() != Some(&later.raw) {
            all.push(within(emitted.recv()).await.unwrap());
        }
        assert_eq!(all, [tx.raw.as_str(), later.raw.as_str()]);
        watcher.stop().await;
    }

    fn sha1(data: &[u8]) -> [u8; 20] {
        let mut state: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
        let mut msg = data.to_vec();
        msg.push(0x80);
        while msg.len() % 64 != 56 {
            msg.push(0);
        }
        msg.extend_from_slice(&(data.len() as u64 * 8).to_be_bytes());
        for chunk in msg.chunks(64) {
            let mut words = [0u32; 80];
            for (word, bytes) in words.iter_mut().zip(chunk.chunks(4)) {
                *word = u32::from_be_bytes(bytes.try_into().unwrap());
            }
            for round in 16..80 {
                words[round] = (words[round - 3] ^ words[round - 8] ^ words[round - 14] ^ words[round - 16])
                    .rotate_left(1);
            }
            let mut work = state;
            for (round, word) in words.iter().enumerate() {
                let [first, second, third, fourth, fifth] = work;
                let (mix, constant) = match round {
                    0..20 => ((second & third) | (!second & fourth), 0x5A82_7999),
                    20..40 => (second ^ third ^ fourth, 0x6ED9_EBA1),
                    40..60 => (
                        (second & third) | (second & fourth) | (third & fourth),
                        0x8F1B_BCDC,
                    ),
                    _ => (second ^ third ^ fourth, 0xCA62_C1D6),
                };
                let next = first
                    .rotate_left(5)
                    .wrapping_add(mix)
                    .wrapping_add(fifth)
                    .wrapping_add(constant)
                    .wrapping_add(*word);
                work = [next, first, second.rotate_left(30), third, fourth];
            }
            for (total, part) in state.iter_mut().zip(work) {
                *total = total.wrapping_add(part);
            }
        }
        let mut out = [0u8; 20];
        for (bytes, word) in out.chunks_mut(4).zip(state) {
            bytes.copy_from_slice(&word.to_be_bytes());
        }
        out
    }

    fn base64(data: &[u8]) -> String {
        const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in data.chunks(3) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
            for i in 0..4 {
                out.push(if i <= chunk.len() {
                    char::from(ALPHABET[(n >> (18 - 6 * i)) as usize & 63])
                } else {
                    '='
                });
            }
        }
        out
    }

    async fn write_frame(stream: &mut tokio::net::TcpStream, opcode: u8, payload: &[u8]) {
        use tokio::io::AsyncWriteExt;
        let mut frame = vec![0x80 | opcode];
        match u8::try_from(payload.len()) {
            Ok(len) if len < 126 => frame.push(len),
            _ => {
                frame.push(126);
                frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
            }
        }
        frame.extend_from_slice(payload);
        stream.write_all(&frame).await.unwrap();
    }

    async fn next_text(stream: &mut tokio::net::TcpStream) -> Option<Vec<u8>> {
        use tokio::io::AsyncReadExt;
        loop {
            let mut head = [0u8; 2];
            stream.read_exact(&mut head).await.ok()?;
            let len = match head[1] & 0x7f {
                126 => {
                    let mut len = [0u8; 2];
                    stream.read_exact(&mut len).await.ok()?;
                    usize::from(u16::from_be_bytes(len))
                }
                127 => {
                    let mut len = [0u8; 8];
                    stream.read_exact(&mut len).await.ok()?;
                    u64::from_be_bytes(len) as usize
                }
                len => usize::from(len),
            };
            let mut mask = [0u8; 4];
            stream.read_exact(&mut mask).await.ok()?;
            let mut payload = vec![0u8; len];
            stream.read_exact(&mut payload).await.ok()?;
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
            match head[0] & 0x0f {
                0x1 => return Some(payload),
                0x9 => write_frame(stream, 0xA, &payload).await,
                _ => {}
            }
        }
    }

    async fn serve_ws(mut stream: tokio::net::TcpStream, subscribed: mpsc::UnboundedSender<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut buf = [0u8; 1024];
            let n = stream.read(&mut buf).await.unwrap();
            if n == 0 {
                return;
            }
            request.extend_from_slice(&buf[..n]);
        }
        let key = String::from_utf8(request)
            .unwrap()
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("sec-websocket-key")
                    .then(|| value.trim().to_string())
            })
            .unwrap();
        let accept = base64(&sha1(
            format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes(),
        ));
        stream
            .write_all(
                format!(
                    "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        while let Some(payload) = next_text(&mut stream).await {
            let req: Value = serde_json::from_slice(&payload).unwrap();
            if req["method"] != "eth_subscribe" || req["params"][0] != SUB_NEW_PENDING {
                continue;
            }
            let reply =
                json!({"jsonrpc": "2.0", "id": req["id"], "result": format!("0x{}", "ab".repeat(32))})
                    .to_string();
            write_frame(&mut stream, 0x1, reply.as_bytes()).await;
            subscribed.send(()).unwrap();
            break;
        }
        let session = async { while next_text(&mut stream).await.is_some() {} };
        let _ = tokio::time::timeout(Duration::from_mins(16), session).await;
    }

    async fn ws_node(subscribed: mpsc::UnboundedSender<()>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let mut connections = 0;
            while let Ok((stream, _)) = listener.accept().await {
                connections += 1;
                if connections == 2 {
                    continue;
                }
                tokio::spawn(serve_ws(stream, subscribed.clone()));
            }
        });
        format!("ws://{addr}")
    }

    #[tokio::test(start_paused = true)]
    async fn a_subscription_dropped_after_the_retry_window_is_retried() {
        let (subscribed, mut subscriptions) = mpsc::unbounded_channel();
        let config = ExecutionConfig {
            websocket_enabled: true,
            ws_address: ws_node(subscribed).await,
            tx_pool_content_enabled: false,
            ..Default::default()
        };
        let watcher = watcher_with("mempool-resubscribe", config).await;
        watcher.start().unwrap();

        subscriptions.recv().await.unwrap();
        let again = tokio::time::timeout(Duration::from_mins(20), subscriptions.recv()).await;

        assert!(
            matches!(again, Ok(Some(()))),
            "no new subscription after a 16 minute session dropped"
        );
        watcher.stop().await;
    }

    async fn processing_watcher(
        network: &str,
        workers: i64,
        txpool: &[&Tx],
    ) -> (Arc<MempoolWatcher>, mpsc::UnboundedReceiver<String>) {
        let config = ExecutionConfig {
            processor_worker_count: workers,
            ..Default::default()
        };
        processing_watcher_with(network, config, txpool).await
    }

    async fn processing_watcher_with(
        network: &str,
        config: ExecutionConfig,
        txpool: &[&Tx],
    ) -> (Arc<MempoolWatcher>, mpsc::UnboundedReceiver<String>) {
        let config = ExecutionConfig {
            tx_pool_content_enabled: false,
            ..config
        };
        let accounts: Map<String, Value> = txpool
            .iter()
            .enumerate()
            .map(|(i, tx)| (format!("0x{i:040x}"), json!({"0": tx.data})))
            .collect();
        let content = json!({"pending": accounts, "queued": {}});
        let rpc = axum::Router::new().route(
            "/",
            axum::routing::post(move |axum::Json(req): axum::Json<Value>| {
                let content = content.clone();
                async move {
                    assert_eq!(req["method"], TXPOOL_CONTENT);
                    axum::Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": content}))
                }
            }),
        );
        let (watcher, emitted) = emitting_watcher(network, config, rpc).await;
        watcher.start().unwrap();
        (watcher, emitted)
    }

    fn pending(watcher: &Arc<MempoolWatcher>) -> Vec<(String, Value)> {
        let mut pending: Vec<(String, Value)> = watcher
            .pending
            .lock()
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
        let txs = transactions();
        let (watcher, mut emitted) = processing_watcher("mempool-one-worker", 1, &[]).await;

        watcher.add_pending(
            txs[0].hash.clone(),
            Some(Arc::new(txs[0].data.clone())),
            "rpc_txpool_content",
        );

        assert_eq!(within(emitted.recv()).await.as_deref(), Some(txs[0].raw.as_str()));
        watcher.stop().await;
    }

    #[tokio::test]
    async fn data_found_after_the_hash_is_processed() {
        let txs = transactions();
        let (announced, unannounced) = (&txs[0], &txs[1]);
        let (watcher, mut emitted) =
            processing_watcher("mempool-data-after-hash", 40, &[announced, unannounced]).await;

        watcher.add_pending(announced.hash.clone(), None, "ws_newPendingTransactions");
        watcher.fetch_txpool().await.unwrap();

        let mut all = vec![
            within(emitted.recv()).await.unwrap(),
            within(emitted.recv()).await.unwrap(),
        ];
        all.sort();
        let mut expected = [announced.raw.as_str(), unannounced.raw.as_str()];
        expected.sort_unstable();
        assert_eq!(all, expected);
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

    #[tokio::test(start_paused = true)]
    async fn a_txpool_snapshot_larger_than_the_queue_is_emitted_in_full() {
        let network = "mempool-snapshot-over-queue";
        let txs = transactions();
        let snapshot: Vec<&Tx> = txs.iter().collect();
        let config = ExecutionConfig {
            processor_worker_count: 2,
            queue_size: 2,
            ..Default::default()
        };
        let (watcher, mut emitted) = processing_watcher_with(network, config, &snapshot).await;

        watcher.fetch_txpool().await.unwrap();

        let mut all = Vec::new();
        for _ in &snapshot {
            all.push(within(emitted.recv()).await.unwrap());
        }
        all.sort();
        let mut expected: Vec<String> = snapshot.iter().map(|t| t.raw.clone()).collect();
        expected.sort();
        assert_eq!(all, expected);
        let rejections = format!("execution_tx_queue_rejections_total{{network_id=\"{network}\"}}");
        assert!(
            !xatu_common::metrics::gather_text()
                .lines()
                .any(|l| l.starts_with(&rejections) && !l.ends_with(" 0")),
            "transactions were rejected"
        );
        watcher.stop().await;
    }
}
