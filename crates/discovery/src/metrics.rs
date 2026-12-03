use std::sync::LazyLock;

use prometheus::{Counter, CounterVec, Gauge, GaugeVec};
use xatu_common::metrics::{counter_vec, gauge_vec, must, register};

pub(crate) struct Metrics {
    pub(crate) discovered_node_records: CounterVec,
    pub(crate) node_record_statuses: CounterVec,
    pub(crate) dialed_node_records: CounterVec,
    pub(crate) dial_failures: CounterVec,
    pub(crate) active_dialing: GaugeVec,
    pub(crate) cache_evictions: CounterVec,
    pub(crate) cache_size: GaugeVec,
}

pub(crate) static METRICS: LazyLock<Metrics> = LazyLock::new(|| {
    let ns = "xatu_discovery";
    let cache = |n: &str| format!("{ns}_cache_duplicate_{n}");
    for (name, help) in [
        ("insertions_total", "Total number of cache insertions"),
        ("hits_total", "Total number of cache hits"),
        ("misses_total", "Total number of cache misses"),
    ] {
        counter_vec(&cache(name), help, &["store"]);
    }
    Metrics {
        discovered_node_records: counter_vec(
            &format!("{ns}_discovered_node_records_total"),
            "Total number of discovered node records",
            &["protocol"],
        ),
        node_record_statuses: counter_vec(
            &format!("{ns}_node_record_statuses_total"),
            "Total number of node record statuses",
            &["network_id", "layer", "fork"],
        ),
        dialed_node_records: counter_vec(
            &format!("{ns}_dialed_node_records_total"),
            "Total number of dialed node records",
            &["result", "layer"],
        ),
        dial_failures: counter_vec(
            &format!("{ns}_dial_failures_total"),
            "Total number of failed node record dials by reason",
            &["layer", "reason"],
        ),
        active_dialing: gauge_vec(
            &format!("{ns}_active_dialing_node_records"),
            "Total number of active dialing node records",
            &["layer"],
        ),
        cache_evictions: counter_vec(
            &cache("evictions_total"),
            "Total number of cache evictions",
            &["store"],
        ),
        cache_size: gauge_vec(&cache("size"), "Current number of items in the cache", &["store"]),
    }
});

// Unlike the other discovery metrics, these names carry no namespace prefix.
pub(crate) struct CrawlerMetrics {
    pub(crate) nodes_processed: Counter,
    pub(crate) pending_dials: Gauge,
    pub(crate) failed: CounterVec,
    pub(crate) successful: CounterVec,
    pub(crate) failed_requests: CounterVec,
    pub(crate) peers: GaugeVec,
    pub(crate) peer_connects: Counter,
    pub(crate) peer_disconnects: Counter,
}

pub(crate) static CRAWLER: LazyLock<CrawlerMetrics> = LazyLock::new(|| CrawlerMetrics {
    nodes_processed: register(must(Counter::new(
        "nodes_processed_total",
        "Number of nodes processed",
    ))),
    pending_dials: register(must(Gauge::new("pending_dials", "Number of pending dials"))),
    failed: counter_vec("failed_total", "Number of failed crawls", &["reason"]),
    successful: counter_vec("successful_total", "Number of successful crawls", &["agent"]),
    failed_requests: counter_vec(
        "failed_requests_total",
        "Number of failed requests",
        &["protocol", "error"],
    ),
    peers: gauge_vec(
        "libp2p_peers",
        "Total number of peers connected",
        &["direction", "state"],
    ),
    peer_connects: register(must(Counter::new(
        "peer_connects_success_total",
        "Total number of successful peer connections",
    ))),
    peer_disconnects: register(must(Counter::new(
        "peer_disconnects_success_total",
        "Total number of successful peer disconnections",
    ))),
});

pub(crate) fn init_crawler() {
    LazyLock::force(&CRAWLER);
}
