use std::{
    collections::HashMap,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

use serde_json::Value;
use tokio::task::JoinSet;

use crate::execution::breaker::State;

use super::{COMPONENT, MempoolWatcher, PendingTxRecord};

pub(super) const GET_TRANSACTION_BY_HASH: &str = "eth_getTransactionByHash";

impl MempoolWatcher {
    pub(super) fn start_processor(self: &Arc<Self>) {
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
                    match crate::execution::process_mempool_transaction(
                        &self.sentry,
                        &self.client,
                        &item.record,
                        &data,
                    )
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

    pub(super) async fn process_batch(self: &Arc<Self>) {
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
            match crate::execution::process_mempool_transaction(&self.sentry, &self.client, &record, &data)
                .await
            {
                Err(e) => {
                    tracing::error!(module = "sentry", component = COMPONENT, error = %e, tx_hash = %hash, "Failed to process transaction");
                    self.metrics.add_outcome("error", 1);
                }
                Ok(()) => self.metrics.add_outcome("success", 1),
            }
            self.pending.lock().remove(hash);
        }
    }
}
