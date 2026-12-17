use std::{
    collections::{HashMap, hash_map::Entry},
    hash::{BuildHasherDefault, Hash, Hasher},
    time::Duration,
};

use parking_lot::Mutex;
use tokio::time::Instant;

const CONSENSUS_TTL: Duration = Duration::from_mins(7);
const SHARDS: usize = 64;
const SWEEP_EVERY_SECS: u32 = 30;

#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0.wrapping_mul(0x9E37_79B9_7F4A_7C15)
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 << 8) | u64::from(*b);
        }
    }

    fn write_u64(&mut self, i: u64) {
        self.0 = i;
    }
}

struct Shard {
    seen: HashMap<u64, u32, BuildHasherDefault<KeyHasher>>,
    next_sweep: u32,
}

pub(crate) struct Duplicates {
    start: Instant,
    ttl: u32,
    shards: Box<[Mutex<Shard>]>,
}

impl Duplicates {
    fn new(ttl: Duration) -> Self {
        Self {
            start: Instant::now(),
            ttl: ttl.as_secs() as u32,
            shards: (0..SHARDS)
                .map(|_| {
                    Mutex::new(Shard {
                        seen: HashMap::default(),
                        next_sweep: SWEEP_EVERY_SECS,
                    })
                })
                .collect(),
        }
    }

    pub(crate) fn seen(&self, key: u64) -> bool {
        let now = self.start.elapsed().as_secs() as u32;
        let ttl = self.ttl;
        let mut shard = self.shards[(key >> 58) as usize % SHARDS].lock();
        if now >= shard.next_sweep {
            shard.seen.retain(|_, at| now.saturating_sub(*at) <= ttl);
            shard.next_sweep = now + SWEEP_EVERY_SECS;
        }
        match shard.seen.entry(key) {
            Entry::Occupied(mut e) => {
                let fresh = now.saturating_sub(*e.get()) <= ttl;
                e.insert(now);
                fresh
            }
            Entry::Vacant(e) => {
                e.insert(now);
                false
            }
        }
    }

    pub(crate) fn forget(&self, key: u64) {
        self.shards[(key >> 58) as usize % SHARDS]
            .lock()
            .seen
            .remove(&key);
    }

    pub(crate) fn seen_bytes(&self, data: &[u8]) -> bool {
        self.seen(hash_bytes(data))
    }
}

impl Default for Duplicates {
    fn default() -> Self {
        Self::new(CONSENSUS_TTL)
    }
}

#[derive(Default)]
pub(crate) struct Latest(Mutex<Option<u64>>);

impl Latest {
    pub(crate) fn repeats(&self, key: u64) -> bool {
        self.0.lock().replace(key) == Some(key)
    }
}

pub(crate) fn hash_bytes(data: &[u8]) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

pub(crate) struct DuplicateCache {
    pub(crate) attestation: Duplicates,
    pub(crate) block: Duplicates,
    pub(crate) block_gossip: Duplicates,
    pub(crate) fast_confirmation: Duplicates,
    pub(crate) chain_reorg: Duplicates,
    pub(crate) finalized_checkpoint: Duplicates,
    pub(crate) head: Latest,
    pub(crate) head_v3: Duplicates,
    pub(crate) voluntary_exit: Duplicates,
    pub(crate) contribution_and_proof: Duplicates,
    pub(crate) blob_sidecar: Duplicates,
    pub(crate) data_column_sidecar: Duplicates,
    pub(crate) execution_payload: Duplicates,
    pub(crate) execution_payload_gossip: Duplicates,
    pub(crate) execution_payload_available: Duplicates,
    pub(crate) execution_payload_bid: Duplicates,
    pub(crate) payload_attestation: Duplicates,
    pub(crate) proposer_preferences: Duplicates,
}

impl DuplicateCache {
    pub(crate) fn new() -> Self {
        let d = || Duplicates::new(CONSENSUS_TTL);
        Self {
            attestation: d(),
            block: d(),
            block_gossip: d(),
            fast_confirmation: d(),
            chain_reorg: d(),
            finalized_checkpoint: d(),
            head: Latest::default(),
            head_v3: d(),
            voluntary_exit: d(),
            contribution_and_proof: d(),
            blob_sidecar: d(),
            data_column_sidecar: d(),
            execution_payload: d(),
            execution_payload_gossip: d(),
            execution_payload_available: d(),
            execution_payload_bid: d(),
            payload_attestation: d(),
            proposer_preferences: d(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_sighting_is_a_duplicate() {
        let c = DuplicateCache::new();
        assert!(!c.block.seen_bytes(b"a"));
        assert!(c.block.seen_bytes(b"a"));
        assert!(!c.block.seen_bytes(b"b"));
        assert!(!c.voluntary_exit.seen_bytes(b"a"));
    }

    #[test]
    fn a_head_is_a_duplicate_only_while_it_stays_the_latest() {
        let c = DuplicateCache::new();
        assert!(!c.head.repeats(1));
        assert!(c.head.repeats(1));
        assert!(!c.head.repeats(2));
        assert!(!c.head.repeats(1));
        assert!(c.head.repeats(1));
    }

    #[tokio::test(start_paused = true)]
    async fn entries_expire_after_the_ttl() {
        let d = Duplicates::new(Duration::ZERO);
        assert!(!d.seen(1));
        assert!(d.seen(1));
        tokio::time::advance(Duration::from_millis(1100)).await;
        assert!(!d.seen(1));
    }
}
