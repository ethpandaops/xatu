use prometheus::CounterVec;
use xatu_common::metrics::counter_vec;

const NAMESPACE: &str = "xatu_cl_mimicry";

#[derive(Clone)]
pub struct Metrics {
    decorated_events: CounterVec,
    events_total: CounterVec,
    events_processed: CounterVec,
    events_filtered: CounterVec,
    sharding_decisions: CounterVec,
}

impl Metrics {
    pub fn new() -> Self {
        Self {
            decorated_events: counter_vec(
                &format!("{NAMESPACE}_decorated_event_total"),
                "Counts number of decorated events when we received them. Neither of the sharding layers have been applied.",
                &["type", "network_id"],
            ),
            events_total: counter_vec(
                &format!("{NAMESPACE}_events_total"),
                "Total number of events received by type",
                &["event_type", "network_id"],
            ),
            events_processed: counter_vec(
                &format!("{NAMESPACE}_events_processed_total"),
                "Number of events processed after sharding",
                &["event_type", "network_id"],
            ),
            events_filtered: counter_vec(
                &format!("{NAMESPACE}_events_filtered_total"),
                "Number of events filtered out by sharding",
                &["event_type", "network_id"],
            ),
            sharding_decisions: counter_vec(
                &format!("{NAMESPACE}_sharding_decisions_total"),
                "Sharding decisions made by reason",
                &["event_type", "reason", "network_id"],
            ),
        }
    }

    pub fn add_event(&self, event_type: &str, network: &str) {
        self.events_total.with_label_values(&[event_type, network]).inc();
    }

    pub fn add_processed_message(&self, count: u64, event_type: &str, network: &str) {
        self.events_processed
            .with_label_values(&[event_type, network])
            .inc_by(count as f64);
    }

    pub fn add_skipped_message(&self, count: u64, event_type: &str, network: &str) {
        self.events_filtered
            .with_label_values(&[event_type, network])
            .inc_by(count as f64);
    }

    pub fn add_sharding_decision(&self, count: u64, event_type: &str, reason: &str, network: &str) {
        self.sharding_decisions
            .with_label_values(&[event_type, reason, network])
            .inc_by(count as f64);
    }

    pub fn add_decorated_event(&self, count: f64, event_type: &str, network: &str) {
        self.decorated_events
            .with_label_values(&[event_type, network])
            .inc_by(count);
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self::new()
    }
}
