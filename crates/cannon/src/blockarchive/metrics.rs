use std::{collections::HashMap, time::Duration};

use prometheus::{CounterVec, HistogramVec};
use xatu_common::metrics;

use super::Slots;

pub(super) struct Metrics {
    pub(super) lookups: CounterVec,
    fetches: CounterVec,
    fetch_duration: HistogramVec,
    fetched_bytes: CounterVec,
    blocks: CounterVec,
    envelopes: CounterVec,
}

impl Metrics {
    pub(super) fn new() -> Self {
        let ns = "xatu_cannon_ethereum_block_archive";
        Self {
            lookups: metrics::counter_vec(
                &format!("{ns}_lookups_total"),
                "Era archive lookups for a slot by result (hit, not_covered, not_canonical, beacon_missing, beacon_error, unavailable, error)",
                &["network", "result"],
            ),
            fetches: metrics::counter_vec(
                &format!("{ns}_fetches_total"),
                "Era fetches by mode (era, range) and result (ok, error)",
                &["network", "mode", "result"],
            ),
            fetch_duration: metrics::histogram_vec(
                &format!("{ns}_fetch_duration_seconds"),
                "Time to download and decode a whole era or an era range",
                vec![0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0],
                &["network", "mode"],
            ),
            fetched_bytes: metrics::counter_vec(
                &format!("{ns}_fetched_bytes_total"),
                "Bytes downloaded from the archive",
                &["network"],
            ),
            blocks: metrics::counter_vec(
                &format!("{ns}_blocks_decoded_total"),
                "Beacon blocks decoded from era files",
                &["network"],
            ),
            envelopes: metrics::counter_vec(
                &format!("{ns}_envelopes_decoded_total"),
                "Execution payload envelopes decoded from era envelope sidecars",
                &["network"],
            ),
        }
    }

    pub(super) fn lookup(&self, network: &str, result: &str) {
        self.lookups.with_label_values(&[network, result]).inc();
    }

    pub(super) fn fetched(
        &self,
        network: &str,
        mode: &str,
        elapsed: Duration,
        size: u64,
        slots: Option<&Slots>,
    ) {
        let (mut blocks, mut envelopes) = (0u64, 0u64);
        for s in slots.into_iter().flat_map(HashMap::values) {
            blocks += u64::from(s.block.is_some());
            envelopes += u64::from(s.envelope.is_some());
        }
        let result = if slots.is_some() { "ok" } else { "error" };
        self.fetches.with_label_values(&[network, mode, result]).inc();
        self.fetch_duration
            .with_label_values(&[network, mode])
            .observe(elapsed.as_secs_f64());
        self.fetched_bytes
            .with_label_values(&[network])
            .inc_by(size as f64);
        self.blocks.with_label_values(&[network]).inc_by(blocks as f64);
        self.envelopes
            .with_label_values(&[network])
            .inc_by(envelopes as f64);
    }
}
