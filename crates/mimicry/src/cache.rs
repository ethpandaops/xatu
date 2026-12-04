use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use alloy_primitives::B256;
use moka::{notification::RemovalCause, policy::EvictionPolicy, sync::Cache};

use crate::{Tasks, metrics::CACHE_METRICS};

const TRANSACTION_CAPACITY: u64 = 1_000_000;

#[derive(Default)]
struct Counters {
    insertions: AtomicU64,
    hits: AtomicU64,
    misses: AtomicU64,
    evictions: AtomicU64,
}

#[derive(Clone)]
pub(crate) struct SharedCache {
    transactions: Cache<B256, ()>,
    counters: Arc<Counters>,
}

impl SharedCache {
    pub(crate) fn new() -> Self {
        let counters = Arc::new(Counters::default());
        let evictions = counters.clone();
        let transactions = Cache::builder()
            .max_capacity(TRANSACTION_CAPACITY)
            .eviction_policy(EvictionPolicy::lru())
            .time_to_idle(Duration::from_secs(3600))
            .eviction_listener(move |_, (), cause: RemovalCause| {
                if cause.was_evicted() {
                    evictions.evictions.fetch_add(1, Ordering::Relaxed);
                }
            })
            .build();
        Self {
            transactions,
            counters,
        }
    }

    pub(crate) fn contains(&self, hash: &B256) -> bool {
        let found = self.transactions.get(hash).is_some();
        let counter = if found {
            &self.counters.hits
        } else {
            &self.counters.misses
        };
        counter.fetch_add(1, Ordering::Relaxed);
        found
    }

    pub(crate) fn get_or_set(&self, hash: B256) -> bool {
        let entry = self.transactions.entry(hash).or_insert_with(|| ());
        if entry.is_fresh() {
            self.counters.misses.fetch_add(1, Ordering::Relaxed);
            self.counters.insertions.fetch_add(1, Ordering::Relaxed);
            false
        } else {
            self.counters.hits.fetch_add(1, Ordering::Relaxed);
            true
        }
    }

    pub(crate) fn spawn_metrics(&self, tasks: &Tasks) {
        let this = self.clone();
        tasks.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(5));
            loop {
                tick.tick().await;
                this.transactions.run_pending_tasks();
                let m = &*CACHE_METRICS;
                let c = &this.counters;
                let store = ["transaction"];
                m.insertions
                    .with_label_values(&store)
                    .set(c.insertions.load(Ordering::Relaxed) as f64);
                m.hits
                    .with_label_values(&store)
                    .set(c.hits.load(Ordering::Relaxed) as f64);
                m.misses
                    .with_label_values(&store)
                    .set(c.misses.load(Ordering::Relaxed) as f64);
                m.evictions
                    .with_label_values(&store)
                    .set(c.evictions.load(Ordering::Relaxed) as f64);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_or_set_reports_previous_presence() {
        let cache = SharedCache::new();
        let hash = B256::repeat_byte(1);
        assert!(!cache.contains(&hash));
        assert!(!cache.get_or_set(hash));
        assert!(cache.get_or_set(hash));
        assert!(cache.contains(&hash));
    }

    #[test]
    fn concurrent_get_or_set_admits_one_caller() {
        let cache = SharedCache::new();
        for i in 0..200u8 {
            let hash = B256::repeat_byte(i);
            let fresh: usize = std::thread::scope(|s| {
                let handles: Vec<_> = (0..4)
                    .map(|_| s.spawn(|| usize::from(!cache.get_or_set(hash))))
                    .collect();
                handles.into_iter().map(|h| h.join().unwrap_or_default()).sum()
            });
            assert_eq!(fresh, 1);
        }
    }
}
