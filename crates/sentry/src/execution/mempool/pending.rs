use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use serde_json::Value;

use super::{COMPONENT, MempoolWatcher, PendingTxRecord, QueueItem};

impl MempoolWatcher {
    pub(super) fn queue_len(&self) -> usize {
        self.queue_tx.max_capacity() - self.queue_tx.capacity()
    }

    pub(super) fn is_processed(&self, hash: &str) -> bool {
        self.processed.lock().contains_key(hash)
    }

    pub(super) fn mark_processed(&self, hash: &str) -> bool {
        let (first, size) = {
            let mut processed = self.processed.lock();
            let first = processed.insert(hash.to_string(), Instant::now()).is_none();
            (first, processed.len())
        };
        self.metrics.set_processed_cache_size(size);
        self.metrics.set_queue_size(self.queue_len());
        first
    }

    pub(super) fn prune_processed(&self) -> usize {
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

    pub(super) fn add_pending(&self, hash: String, tx_data: Option<Arc<Value>>, source: &str) {
        let Some(item) = self.track_pending(hash, tx_data, source) else {
            return;
        };
        match self.queue_tx.try_send(item) {
            Ok(()) => self.count_queued(),
            Err(_) => self.metrics.add_queue_rejections(1),
        }
    }

    pub(super) async fn add_pending_when_queue_has_room(
        &self,
        hash: String,
        tx_data: Arc<Value>,
        source: &str,
    ) {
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

    pub(super) fn track_pending(
        &self,
        hash: String,
        tx_data: Option<Arc<Value>>,
        source: &str,
    ) -> Option<QueueItem> {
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

    pub(super) async fn run_pending_pruner(self: Arc<Self>) {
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
}
