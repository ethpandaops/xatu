use std::sync::LazyLock;

use prometheus::{CounterVec, GaugeVec};
use sha2::{Digest, Sha256};
use xatu_common::metrics::{counter_vec, gauge_vec};

pub(crate) struct Metrics {
    pub(crate) decorated_events: CounterVec,
    pub(crate) connected_peers: GaugeVec,
    pub(crate) connected_peer_start_time: GaugeVec,
    pub(crate) disconnects: CounterVec,
    pub(crate) inbound_peers: GaugeVec,
    pub(crate) inbound_connections: CounterVec,
}

pub(crate) static METRICS: LazyLock<Metrics> = LazyLock::new(|| Metrics {
    decorated_events: counter_vec(
        "xatu_mimicry_decorated_event_total",
        "Total number of decorated events received",
        &["type", "network_id"],
    ),
    connected_peers: gauge_vec(
        "xatu_mimicry_execution_connected_peers",
        "Current execution P2P peers connected by implementation and network",
        &["implementation", "network_id"],
    ),
    connected_peer_start_time: gauge_vec(
        "xatu_mimicry_execution_connected_peer_start_time_seconds",
        "Unix timestamp when an execution P2P peer connection reached eth status",
        &["implementation", "network_id", "node_record_hash"],
    ),
    disconnects: counter_vec(
        "xatu_mimicry_execution_disconnects_total",
        "Execution P2P peer disconnects by implementation and reason",
        &["implementation", "reason"],
    ),
    inbound_peers: gauge_vec(
        "xatu_mimicry_execution_inbound_peers",
        "Current execution P2P peers that dialed this node, by implementation and network",
        &["implementation", "network_id"],
    ),
    inbound_connections: counter_vec(
        "xatu_mimicry_execution_inbound_connections_total",
        "Execution P2P connections peers dialed to this node, by result",
        &["result"],
    ),
});

pub(crate) struct PeerCountMetrics {
    pub(crate) peers: GaugeVec,
}

pub(crate) static STATIC_METRICS: LazyLock<PeerCountMetrics> = LazyLock::new(|| PeerCountMetrics {
    peers: gauge_vec(
        "xatu_mimicry_coordinator_static_peers_total",
        "Total number of peers",
        &["status"],
    ),
});

pub(crate) struct XatuMetrics {
    pub(crate) peers: GaugeVec,
    pub(crate) connection_attempts: GaugeVec,
    pub(crate) node_record_statuses: CounterVec,
}

pub(crate) static XATU_METRICS: LazyLock<XatuMetrics> = LazyLock::new(|| XatuMetrics {
    peers: gauge_vec(
        "xatu_mimicry_coordinator_xatu_peers_total",
        "Total number of peers",
        &["status"],
    ),
    connection_attempts: gauge_vec(
        "xatu_mimicry_coordinator_xatu_peer_connection_attempts_total",
        "Total number of peer connection attempts",
        &[],
    ),
    node_record_statuses: counter_vec(
        "xatu_mimicry_coordinator_xatu_node_record_statuses_total",
        "Total number of node record statuses",
        &["network_id", "forkIDHash"],
    ),
});

pub(crate) struct CacheMetrics {
    pub(crate) insertions: GaugeVec,
    pub(crate) hits: GaugeVec,
    pub(crate) misses: GaugeVec,
    pub(crate) evictions: GaugeVec,
}

pub(crate) static CACHE_METRICS: LazyLock<CacheMetrics> = LazyLock::new(|| {
    let name = |n: &str| format!("xatu_mimicry_coordinator_cache_{n}");
    CacheMetrics {
        insertions: gauge_vec(
            &name("shared_insertions_total"),
            "Total number of shared insertions",
            &["store"],
        ),
        hits: gauge_vec(
            &name("shared_hits_total"),
            "Total number of shared hits",
            &["store"],
        ),
        misses: gauge_vec(
            &name("shared_misses_total"),
            "Total number of shared misses",
            &["store"],
        ),
        evictions: gauge_vec(
            &name("shared_evictions_total"),
            "Total number of shared evictions",
            &["store"],
        ),
    }
});

pub(crate) fn normalize_label(value: &str) -> &str {
    if value.is_empty() { "unknown" } else { value }
}

pub(crate) fn hash_label(value: &str) -> String {
    if value.is_empty() {
        return "unknown".into();
    }
    let sum = Sha256::digest(value.as_bytes());
    hex::encode(&sum[..8])
}
