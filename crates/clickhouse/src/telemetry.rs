use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use prometheus::{Counter, CounterVec, Gauge, GaugeVec, HistogramOpts, HistogramVec, Opts};
use xatu_common::metrics::{must, register};

pub struct Metrics {
    pub messages_routed: CounterVec,
    pub messages_dropped: CounterVec,
    pub rows_written: CounterVec,
    pub write_errors: CounterVec,
    pub write_duration: HistogramVec,
    pub batch_size: HistogramVec,
    pub flatten_errors: CounterVec,
    pub event_lag: HistogramVec,
    pub write_retries: CounterVec,
    pub adaptive_limiter_limit: GaugeVec,
    pub adaptive_limiter_inflight: GaugeVec,
    pub adaptive_limiter_queued: GaugeVec,
    pub adaptive_limiter_rejections: CounterVec,
    pub chgo_pool_acquired_resources: Gauge,
    pub chgo_pool_idle_resources: Gauge,
    pub chgo_pool_constructing_resources: Gauge,
    pub chgo_pool_total_resources: Gauge,
    pub chgo_pool_max_resources: Gauge,
    pub chgo_pool_acquire_duration: Gauge,
    pub chgo_pool_empty_acquire_wait_time: Gauge,
    pub chgo_pool_acquire_total: Counter,
    pub chgo_pool_empty_acquire_total: Counter,
    pub chgo_pool_canceled_acquire_total: Counter,
}

static CACHE: LazyLock<Mutex<HashMap<String, Arc<Metrics>>>> = LazyLock::new(Default::default);

fn opts(ns: &str, sub: &str, name: &str, help: &str) -> Opts {
    Opts::new(name, help).namespace(ns).subsystem(sub)
}

impl Metrics {
    /// Metrics for a namespace and subsystem written in code, where an invalid metric name is a
    /// programming error.
    pub fn new(namespace: &'static str, subsystem: &'static str) -> Arc<Self> {
        must(Self::try_new(namespace, subsystem))
    }

    /// Metrics for a configured namespace and subsystem, failing when they do not form valid metric
    /// names.
    pub fn try_new(namespace: &str, subsystem: &str) -> prometheus::Result<Arc<Self>> {
        let ns = if namespace.is_empty() { "xatu" } else { namespace };
        let sub = if subsystem.is_empty() {
            "clickhouse"
        } else {
            subsystem
        };
        let key = format!("{ns}/{sub}");
        let mut cache = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(m) = cache.get(&key) {
            return Ok(m.clone());
        }
        let counter = |name: &str, help: &str, labels: &[&str]| {
            CounterVec::new(opts(ns, sub, name, help), labels).map(register)
        };
        let gauge = |name: &str, help: &str, labels: &[&str]| {
            GaugeVec::new(opts(ns, sub, name, help), labels).map(register)
        };
        let single_gauge = |name: &str, help: &str| Gauge::with_opts(opts(ns, sub, name, help)).map(register);
        let single_counter =
            |name: &str, help: &str| Counter::with_opts(opts(ns, sub, name, help)).map(register);
        let histogram = |name: &str, help: &str, buckets: Vec<f64>, labels: &[&str]| {
            HistogramVec::new(
                HistogramOpts::from(opts(ns, sub, name, help)).buckets(buckets),
                labels,
            )
            .map(register)
        };
        let m = Arc::new(Self {
            messages_routed: counter(
                "messages_routed_total",
                "Total number of messages routed to a route.",
                &["event_name", "table"],
            )?,
            messages_dropped: counter(
                "messages_dropped_total",
                "Total number of messages dropped (no flattener, disabled, or filtered).",
                &["event_name", "reason"],
            )?,
            rows_written: counter(
                "rows_written_total",
                "Total number of rows written to ClickHouse.",
                &["table"],
            )?,
            write_errors: counter(
                "write_errors_total",
                "Total number of ClickHouse write errors.",
                &["table"],
            )?,
            write_duration: histogram(
                "write_duration_seconds",
                "Duration of ClickHouse batch writes.",
                vec![0.01, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0, 30.0],
                &["table"],
            )?,
            batch_size: histogram(
                "batch_size",
                "Number of rows per ClickHouse batch write.",
                vec![
                    1.0,
                    10.0,
                    100.0,
                    1000.0,
                    10000.0,
                    50000.0,
                    100_000.0,
                    200_000.0,
                    500_000.0,
                    1_000_000.0,
                ],
                &["table"],
            )?,
            flatten_errors: counter(
                "flatten_errors_total",
                "Total number of flattener errors.",
                &["event_name", "table"],
            )?,
            event_lag: histogram(
                "event_lag_seconds",
                "Lag between the event timestamp and the wall clock time at routing.",
                vec![
                    1.0, 5.0, 10.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0, 7200.0, 14400.0,
                ],
                &["event_name"],
            )?,
            write_retries: counter(
                "write_retries_total",
                "Total number of ch-go operation retry attempts after transient errors.",
                &["operation"],
            )?,
            adaptive_limiter_limit: gauge(
                "adaptive_limiter_limit",
                "Current adaptive concurrency limit per table.",
                &["table"],
            )?,
            adaptive_limiter_inflight: gauge(
                "adaptive_limiter_inflight",
                "Current number of in-flight permits per table.",
                &["table"],
            )?,
            adaptive_limiter_queued: gauge(
                "adaptive_limiter_queued",
                "Current number of queued permit requests per table.",
                &["table"],
            )?,
            adaptive_limiter_rejections: counter(
                "adaptive_limiter_rejections_total",
                "Total number of requests rejected by the adaptive concurrency limiter.",
                &["table"],
            )?,
            chgo_pool_acquired_resources: single_gauge(
                "chgo_pool_acquired_resources",
                "Number of currently acquired ch-go pool connections.",
            )?,
            chgo_pool_idle_resources: single_gauge(
                "chgo_pool_idle_resources",
                "Number of currently idle ch-go pool connections.",
            )?,
            chgo_pool_constructing_resources: single_gauge(
                "chgo_pool_constructing_resources",
                "Number of currently constructing ch-go pool connections.",
            )?,
            chgo_pool_total_resources: single_gauge(
                "chgo_pool_total_resources",
                "Total number of ch-go pool connections.",
            )?,
            chgo_pool_max_resources: single_gauge(
                "chgo_pool_max_resources",
                "Configured maximum number of ch-go pool connections.",
            )?,
            chgo_pool_acquire_duration: single_gauge(
                "chgo_pool_acquire_duration_seconds",
                "Cumulative time spent acquiring ch-go pool connections.",
            )?,
            chgo_pool_empty_acquire_wait_time: single_gauge(
                "chgo_pool_empty_acquire_wait_time_seconds",
                "Cumulative wait time when ch-go pool had no idle connections.",
            )?,
            chgo_pool_acquire_total: single_counter(
                "chgo_pool_acquire_total",
                "Total number of successful ch-go pool acquires.",
            )?,
            chgo_pool_empty_acquire_total: single_counter(
                "chgo_pool_empty_acquire_total",
                "Total number of acquires that waited for a ch-go pool connection.",
            )?,
            chgo_pool_canceled_acquire_total: single_counter(
                "chgo_pool_canceled_acquire_total",
                "Total number of canceled ch-go pool acquire attempts.",
            )?,
        });
        cache.insert(key, m.clone());
        Ok(m)
    }
}

pub struct LogSampler {
    interval: Duration,
    entries: Mutex<HashMap<String, (Instant, i64)>>,
}

impl LogSampler {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn allow(&self, key: &str) -> (bool, i64) {
        let now = Instant::now();
        let mut entries = self
            .entries
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match entries.get_mut(key) {
            None => {
                entries.insert(key.to_string(), (now, 0));
                (true, 0)
            }
            Some(entry) if now.duration_since(entry.0) < self.interval => {
                entry.1 += 1;
                (false, 0)
            }
            Some(entry) => {
                let suppressed = entry.1;
                *entry = (now, 0);
                (true, suppressed)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sampler_suppresses_within_interval() {
        let s = LogSampler::new(Duration::from_secs(60));
        assert_eq!(s.allow("a"), (true, 0));
        assert_eq!(s.allow("a"), (false, 0));
        assert_eq!(s.allow("b"), (true, 0));
    }
}
