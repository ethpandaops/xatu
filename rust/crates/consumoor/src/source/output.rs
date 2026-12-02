use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{Result, anyhow};
use prost::Message as _;
use prost_reflect::{DescriptorPool, DeserializeOptions, DynamicMessage, MessageDescriptor};
use tokio::sync::watch;
use xatu_proto::xatu::DecoratedEvent;

use super::dlq::{KafkaMeta, RejectSink, RejectedRecord};
use xatu_clickhouse::router::{Engine, Status, event_name_str};
use xatu_clickhouse::telemetry::{LogSampler, Metrics};
use xatu_clickhouse::{FlushResult, TableEvents, Writer};

const REJECT_DECODE: &str = "decode_error";
const REJECT_ROUTE: &str = "route_rejected";
const REJECT_WRITE_PERMANENT: &str = "write_permanent";
const REJECT_INVALID_EVENT: &str = "invalid_event";

static DECORATED_EVENT_DESCRIPTOR: LazyLock<Option<MessageDescriptor>> = LazyLock::new(|| {
    DescriptorPool::decode(xatu_proto::FILE_DESCRIPTOR_SET)
        .ok()
        .and_then(|p| p.get_message_by_name("xatu.DecoratedEvent"))
});

pub fn decode_event(encoding: &str, data: &[u8]) -> Result<DecoratedEvent> {
    if encoding == "protobuf" {
        return DecoratedEvent::decode(data).map_err(|e| anyhow!("protobuf unmarshal: {e}"));
    }
    match serde_json::from_slice::<DecoratedEvent>(data) {
        Ok(ev) => Ok(ev),
        Err(strict_err) => {
            let desc = DECORATED_EVENT_DESCRIPTOR
                .as_ref()
                .ok_or_else(|| anyhow!("json unmarshal: {strict_err}"))?;
            let mut de = serde_json::Deserializer::from_slice(data);
            let opts = DeserializeOptions::new().deny_unknown_fields(false);
            let msg = DynamicMessage::deserialize_with_options(desc.clone(), &mut de, &opts)
                .map_err(|e| anyhow!("json unmarshal: {e}"))?;
            msg.transcode_to::<DecoratedEvent>()
                .map_err(|e| anyhow!("json unmarshal: {e}"))
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GroupRetryConfig {
    pub max_attempts: i64,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

pub struct Message {
    pub payload: Vec<u8>,
    pub kafka: KafkaMeta,
}

struct GroupMessage {
    index: usize,
    event: Arc<DecoratedEvent>,
}

const COMPONENT: &str = "benthos_clickhouse_output";

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

pub struct Output {
    pub topic: String,
    pub encoding: String,
    pub router: Arc<Engine>,
    pub writer: Arc<Writer>,
    pub metrics: Arc<Metrics>,
    pub reject: Option<Arc<RejectSink>>,
    pub output_batch_count: usize,
    pub sampler: LogSampler,
    pub group_retry: GroupRetryConfig,
    pub shutdown: watch::Receiver<bool>,
}

pub type Failures = BTreeMap<usize, String>;

impl Output {
    pub async fn write_batch(&self, msgs: &[Message]) -> Failures {
        let mut failures = Failures::new();
        let Some(first) = msgs.first() else {
            return failures;
        };
        let topic = first.kafka.topic.as_str();
        let trigger = if self.output_batch_count > 0 && msgs.len() >= self.output_batch_count {
            "count"
        } else {
            "timeout"
        };
        self.metrics
            .batch_flush_trigger
            .with_label_values(&[topic, trigger])
            .inc();

        let mut groups: HashMap<&'static str, Vec<GroupMessage>> = HashMap::with_capacity(16);
        let mut order: Vec<&'static str> = Vec::new();
        for (i, msg) in msgs.iter().enumerate() {
            self.metrics
                .messages_consumed
                .with_label_values(&[msg.kafka.topic.as_str()])
                .inc();
            let event = match decode_event(&self.encoding, &msg.payload) {
                Ok(ev) => Arc::new(ev),
                Err(err) => {
                    self.metrics
                        .decode_errors
                        .with_label_values(&[msg.kafka.topic.as_str()])
                        .inc();
                    let (ok, suppressed) = self.sampler.allow(&format!("decode:{}", msg.kafka.topic));
                    if ok {
                        let suppressed = (suppressed > 0).then_some(suppressed);
                        tracing::warn!(component = COMPONENT, error = %err, topic = %msg.kafka.topic, partition = msg.kafka.partition, offset = msg.kafka.offset, suppressed, "Failed to decode message");
                    }
                    let rec = RejectedRecord {
                        reason: REJECT_DECODE,
                        err: err.to_string(),
                        payload: &msg.payload,
                        event_name: String::new(),
                        kafka: &msg.kafka,
                    };
                    if let Err(e) = self.reject_message(&rec).await {
                        failures.insert(i, e);
                    }
                    continue;
                }
            };
            let outcome = self.router.route(&event);
            match outcome.status {
                Status::Rejected => {
                    let rec = RejectedRecord {
                        reason: REJECT_ROUTE,
                        err: "route rejected message".into(),
                        payload: &msg.payload,
                        event_name: event_name_str(&event),
                        kafka: &msg.kafka,
                    };
                    if let Err(e) = self.reject_message(&rec).await {
                        failures.insert(i, e);
                    }
                    continue;
                }
                Status::Errored => {
                    failures.insert(
                        i,
                        format!(
                            "no route registered for event {} — offset will not advance until a route is deployed",
                            event_name_str(&event)
                        ),
                    );
                    continue;
                }
                Status::Delivered => {}
            }
            for table in outcome.tables {
                let group = groups.entry(table).or_insert_with(|| {
                    order.push(table);
                    Vec::with_capacity(8)
                });
                group.push(GroupMessage {
                    index: i,
                    event: event.clone(),
                });
            }
        }

        for table in order {
            if let Some(group) = groups.remove(table) {
                self.process_group(msgs, &mut failures, table, &group).await;
            }
        }
        failures
    }

    async fn process_group(
        &self,
        msgs: &[Message],
        failures: &mut Failures,
        table: &'static str,
        group: &[GroupMessage],
    ) {
        let events: Vec<Arc<DecoratedEvent>> = group.iter().map(|g| g.event.clone()).collect();
        let mut table_events: TableEvents = HashMap::from([(table, events)]);
        let mut all_invalid: Vec<Arc<DecoratedEvent>> = Vec::new();
        let mut delay = self.group_retry.base_delay.min(self.group_retry.max_delay);
        let mut shutdown = self.shutdown.clone();
        let mut attempt: i64 = 0;
        let last: FlushResult = loop {
            let result = self.writer.flush_table_events(table_events.clone()).await;
            all_invalid.extend(result.invalid_events.iter().cloned());
            if result.is_ok() || !result.any_transient() {
                break result;
            }
            if self.group_retry.max_attempts > 0 && attempt >= self.group_retry.max_attempts {
                break result;
            }
            table_events.retain(|t, _| result.table_errors.contains_key(*t));
            attempt += 1;
            if *shutdown.borrow() {
                for g in group {
                    failures.insert(g.index, "context canceled".into());
                }
                return;
            }
            let mut tables: Vec<&str> = table_events.keys().copied().collect();
            tables.sort_unstable();
            let (ok, suppressed) = self.sampler.allow(&format!("group_retry:{}", tables.join(",")));
            if ok {
                let suppressed = (suppressed > 0).then_some(suppressed);
                tracing::warn!(component = COMPONENT, topic = %self.topic, error = %result.error_message().unwrap_or_default(), tables = ?tables, attempt, max_attempts = self.group_retry.max_attempts, delay = nanos(delay), suppressed, "Retrying failed tables with backoff");
            }
            if let Some(g) = group.first() {
                self.metrics
                    .group_retries
                    .with_label_values(&[event_name_str(&g.event).as_str()])
                    .inc();
            }
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                _ = shutdown.changed() => {
                    for g in group {
                        failures.insert(g.index, "context canceled".into());
                    }
                    return;
                }
            }
            delay = (delay * 2).min(self.group_retry.max_delay);
        };

        let mut seen: Vec<usize> = Vec::new();
        for ev in &all_invalid {
            let ptr = Arc::as_ptr(ev) as usize;
            if seen.contains(&ptr) {
                continue;
            }
            seen.push(ptr);
            if let Some(g) = group.iter().find(|g| Arc::ptr_eq(&g.event, ev)) {
                let msg = &msgs[g.index];
                let rec = RejectedRecord {
                    reason: REJECT_INVALID_EVENT,
                    err: "invalid event: permanently unflattenable".into(),
                    payload: &msg.payload,
                    event_name: event_name_str(ev),
                    kafka: &msg.kafka,
                };
                if let Err(e) = self.reject_message(&rec).await {
                    failures.insert(g.index, e);
                }
            }
        }

        let Some(err) = last.error_message() else {
            return;
        };
        if last.is_permanent() {
            for g in group {
                let msg = &msgs[g.index];
                let rec = RejectedRecord {
                    reason: REJECT_WRITE_PERMANENT,
                    err: err.clone(),
                    payload: &msg.payload,
                    event_name: event_name_str(&g.event),
                    kafka: &msg.kafka,
                };
                if let Err(e) = self.reject_message(&rec).await {
                    failures.insert(g.index, e);
                }
            }
            tracing::warn!(component = COMPONENT, topic = %self.topic, error = %err, dlq_enabled = self.reject.is_some(), "Permanent write error during group flush");
        } else {
            for g in group {
                failures.insert(g.index, err.clone());
            }
        }
    }

    async fn reject_message(&self, record: &RejectedRecord<'_>) -> Result<(), String> {
        let Some(sink) = &self.reject else {
            self.metrics
                .messages_rejected
                .with_label_values(&[record.reason])
                .inc();
            if record.reason == REJECT_ROUTE || record.reason == REJECT_INVALID_EVENT {
                return Ok(());
            }
            return Err(format!(
                "no DLQ configured for rejected message ({}): {}",
                record.reason, record.err
            ));
        };
        if let Err(e) = sink.write(record).await {
            self.metrics.dlq_errors.with_label_values(&[record.reason]).inc();
            return Err(format!("writing rejected message to dlq: {e}"));
        }
        self.metrics
            .messages_rejected
            .with_label_values(&[record.reason])
            .inc();
        self.metrics.dlq_writes.with_label_values(&[record.reason]).inc();
        Ok(())
    }
}
