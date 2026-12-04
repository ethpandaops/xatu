use std::sync::Arc;

use prometheus::{CounterVec, Gauge, GaugeVec, Opts};
use xatu_common::metrics::{must, register};

/// Consumoor's Kafka-side metrics, `xatu_<subsystem>_*`. The writer and router
/// metrics of the same subsystem live in `xatu_clickhouse::telemetry::Metrics`.
pub struct Metrics {
    pub messages_consumed: CounterVec,
    pub messages_rejected: CounterVec,
    pub decode_errors: CounterVec,
    pub dlq_writes: CounterVec,
    pub dlq_errors: CounterVec,
    pub batch_flush_trigger: CounterVec,
    pub active_topics: Gauge,
    pub kafka_consumer_lag: GaugeVec,
    pub output_max_in_flight: GaugeVec,
    pub group_retries: CounterVec,
}

impl Metrics {
    pub fn new(subsystem: &'static str) -> Arc<Self> {
        let opts = |name: &str, help: &str| Opts::new(name, help).namespace("xatu").subsystem(subsystem);
        let counter = |name: &str, help: &str, labels: &[&str]| {
            register(must(CounterVec::new(opts(name, help), labels)))
        };
        let gauge =
            |name: &str, help: &str, labels: &[&str]| register(must(GaugeVec::new(opts(name, help), labels)));
        Arc::new(Self {
            messages_consumed: counter(
                "messages_consumed_total",
                "Total number of Kafka messages consumed.",
                &["topic"],
            ),
            messages_rejected: counter(
                "messages_rejected_total",
                "Total number of permanently rejected messages.",
                &["reason"],
            ),
            decode_errors: counter(
                "decode_errors_total",
                "Total number of message decode errors.",
                &["topic"],
            ),
            dlq_writes: counter(
                "dlq_writes_total",
                "Total number of rejected messages successfully written to DLQ.",
                &["reason"],
            ),
            dlq_errors: counter(
                "dlq_errors_total",
                "Total number of DLQ publish errors for rejected messages.",
                &["reason"],
            ),
            batch_flush_trigger: counter(
                "batch_flush_trigger_total",
                "Total number of batch flushes by trigger type (count or timeout).",
                &["topic", "trigger"],
            ),
            active_topics: register(must(Gauge::with_opts(opts(
                "active_topics",
                "Current number of Kafka topics matching configured patterns.",
            )))),
            kafka_consumer_lag: gauge(
                "kafka_consumer_lag",
                "Kafka consumer group lag per topic and partition.",
                &["topic", "partition", "consumer_group"],
            ),
            output_max_in_flight: gauge(
                "output_max_in_flight",
                "Configured maximum number of concurrent batch writes per stream.",
                &["topic"],
            ),
            group_retries: counter(
                "group_retries_total",
                "Total number of group-level retry attempts for partial table failures.",
                &["event_name"],
            ),
        })
    }
}
