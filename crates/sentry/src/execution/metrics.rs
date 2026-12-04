use std::sync::OnceLock;

use prometheus::{CounterVec, GaugeVec, HistogramVec};
use xatu_common::metrics::{counter_vec, gauge_vec, histogram_vec, must};

struct Vecs {
    received: CounterVec,
    pending: GaugeVec,
    queue_size: GaugeVec,
    queue_rejections: CounterVec,
    queue_throughput: CounterVec,
    rpc_duration: HistogramVec,
    batch_duration: HistogramVec,
    by_source: CounterVec,
    outcome: CounterVec,
    websocket: GaugeVec,
    breaker: GaugeVec,
    processed_cache: GaugeVec,
}

fn vecs() -> &'static Vecs {
    static VECS: OnceLock<Vecs> = OnceLock::new();
    VECS.get_or_init(|| {
        let net = &["network_id"];
        counter_vec(
            "execution_tx_watcher_processed_total",
            "Total number of transactions processed by the watcher",
            net,
        );
        counter_vec(
            "execution_tx_watcher_expired_total",
            "Total number of transactions expired in the watcher",
            net,
        );
        Vecs {
            received: counter_vec(
                "execution_tx_watcher_received_total",
                "Total number of transactions received by the watcher",
                net,
            ),
            pending: gauge_vec(
                "execution_tx_watcher_pending",
                "Current number of pending transactions in the watcher",
                net,
            ),
            queue_size: gauge_vec(
                "execution_tx_queue_size",
                "Current number of transactions in the processing queue",
                net,
            ),
            queue_rejections: counter_vec(
                "execution_tx_queue_rejections_total",
                "Total number of transactions rejected due to queue being full",
                net,
            ),
            queue_throughput: counter_vec(
                "execution_tx_queue_throughput_total",
                "Total number of transactions that have passed through the queue",
                net,
            ),
            rpc_duration: histogram_vec(
                "execution_tx_rpc_request_duration_seconds",
                "Duration of RPC requests in seconds",
                must(prometheus::exponential_buckets(0.01, 2.0, 15)),
                &["network_id", "method"],
            ),
            batch_duration: histogram_vec(
                "execution_tx_batch_processing_duration_seconds",
                "Duration of batch processing in seconds",
                must(prometheus::exponential_buckets(0.001, 2.0, 10)),
                net,
            ),
            by_source: counter_vec(
                "execution_tx_by_source_total",
                "Total number of transactions by source",
                &["network_id", "source"],
            ),
            outcome: counter_vec(
                "execution_tx_processing_outcome_total",
                "Outcome of transaction processing",
                &["network_id", "outcome"],
            ),
            websocket: gauge_vec(
                "execution_tx_websocket_connected",
                "Whether websocket is currently connected (1) or disconnected (0)",
                net,
            ),
            breaker: gauge_vec(
                "execution_tx_circuit_breaker_state",
                "Current state of the circuit breaker (0=closed, 1=half-open, 2=open)",
                &["network_id", "breaker_name"],
            ),
            processed_cache: gauge_vec(
                "execution_tx_processed_cache_size",
                "Current size of the processed transaction cache",
                net,
            ),
        }
    })
}

#[derive(Clone)]
pub(crate) struct Metrics {
    network: String,
}

impl Metrics {
    pub(crate) fn new(network: &str) -> Self {
        vecs();
        Self {
            network: network.to_string(),
        }
    }

    pub(crate) fn add_received(&self, n: u64) {
        vecs()
            .received
            .with_label_values(&[&self.network])
            .inc_by(n as f64);
    }

    pub(crate) fn set_pending(&self, n: usize) {
        vecs().pending.with_label_values(&[&self.network]).set(n as f64);
    }

    pub(crate) fn set_queue_size(&self, n: usize) {
        vecs()
            .queue_size
            .with_label_values(&[&self.network])
            .set(n as f64);
    }

    pub(crate) fn add_queue_rejections(&self, n: u64) {
        vecs()
            .queue_rejections
            .with_label_values(&[&self.network])
            .inc_by(n as f64);
    }

    pub(crate) fn add_queue_throughput(&self, n: u64) {
        vecs()
            .queue_throughput
            .with_label_values(&[&self.network])
            .inc_by(n as f64);
    }

    pub(crate) fn observe_rpc_duration(&self, method: &str, seconds: f64) {
        vecs()
            .rpc_duration
            .with_label_values(&[&self.network, method])
            .observe(seconds);
    }

    pub(crate) fn observe_batch_duration(&self, seconds: f64) {
        vecs()
            .batch_duration
            .with_label_values(&[&self.network])
            .observe(seconds);
    }

    pub(crate) fn add_by_source(&self, source: &str, n: u64) {
        vecs()
            .by_source
            .with_label_values(&[&self.network, source])
            .inc_by(n as f64);
    }

    pub(crate) fn add_outcome(&self, outcome: &str, n: usize) {
        vecs()
            .outcome
            .with_label_values(&[&self.network, outcome])
            .inc_by(n as f64);
    }

    pub(crate) fn set_websocket_connected(&self, connected: bool) {
        vecs()
            .websocket
            .with_label_values(&[&self.network])
            .set(if connected { 1.0 } else { 0.0 });
    }

    pub(crate) fn set_processed_cache_size(&self, n: usize) {
        vecs()
            .processed_cache
            .with_label_values(&[&self.network])
            .set(n as f64);
    }

    pub(crate) fn set_breaker_state(&self, breaker: &str, state: &str) {
        let value = match state {
            "closed" => 0.0,
            "half-open" => 1.0,
            "open" => 2.0,
            _ => -1.0,
        };
        vecs()
            .breaker
            .with_label_values(&[&self.network, breaker])
            .set(value);
    }
}
