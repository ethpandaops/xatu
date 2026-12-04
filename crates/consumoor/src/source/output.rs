use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow};
use prost::Message as _;
use prost_reflect::{DescriptorPool, DeserializeOptions, DynamicMessage, MessageDescriptor};
use tokio::sync::watch;
use xatu_proto::xatu::DecoratedEvent;

use super::dlq::{KafkaMeta, RejectSink, RejectedRecord};
use crate::metrics::Metrics;
use xatu_clickhouse::router::{Engine, Status, event_name_str};
use xatu_clickhouse::telemetry::LogSampler;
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

/// Per-table retry state shared by every batch the consumer writes. While a
/// table's writes fail transiently, one batch at a time takes its retry and
/// the others wait for its outcome, so an outage costs about one failing write
/// per backoff interval per table however many batches are in flight.
#[derive(Default)]
pub struct RetryGates {
    tables: Mutex<HashMap<&'static str, Arc<RetryGate>>>,
}

#[derive(Default)]
struct RetryGate {
    failing: AtomicBool,
    turn: tokio::sync::Mutex<()>,
}

impl RetryGates {
    fn get(&self, table: &'static str) -> Arc<RetryGate> {
        self.tables
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(table)
            .or_default()
            .clone()
    }
}

#[derive(Debug, Clone, Copy)]
pub struct GroupRetryConfig {
    pub max_attempts: i64,
    pub base_delay: Duration,
    pub max_delay: Duration,
}

/// A Kafka message and the tables it has been written to so far.
#[derive(Clone)]
pub struct Message {
    pub payload: Vec<u8>,
    pub kafka: KafkaMeta,
    written: BTreeSet<&'static str>,
}

impl Message {
    pub fn new(payload: Vec<u8>, kafka: KafkaMeta) -> Self {
        Self {
            payload,
            kafka,
            written: BTreeSet::new(),
        }
    }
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
    pub retry_gates: Arc<RetryGates>,
    pub shutdown: watch::Receiver<bool>,
}

pub type Failures = BTreeMap<usize, String>;

impl Output {
    /// Writes each message to every table its event routes to and has not been
    /// written to by an earlier call, and records the tables that succeed in the
    /// message, so passing a failed message again retries only its failed tables.
    /// Tables are written concurrently. Returns the messages that must be
    /// replayed, by index.
    pub async fn write_batch(&self, msgs: &mut [Message]) -> Failures {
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
                if msg.written.contains(table) {
                    continue;
                }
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

        let groups: Vec<(&'static str, Vec<GroupMessage>)> = order
            .into_iter()
            .filter_map(|table| groups.remove(table).map(|group| (table, group)))
            .collect();
        let shared: &[Message] = msgs;
        let results = futures::future::join_all(
            groups
                .iter()
                .map(|(table, group)| self.process_group(shared, table, group)),
        )
        .await;
        for ((table, group), group_failures) in groups.iter().zip(results) {
            for g in group {
                match group_failures.get(&g.index) {
                    Some(err) => {
                        failures.entry(g.index).or_insert_with(|| err.clone());
                    }
                    None => {
                        msgs[g.index].written.insert(table);
                    }
                }
            }
        }
        failures
    }

    async fn process_group(&self, msgs: &[Message], table: &'static str, group: &[GroupMessage]) -> Failures {
        let mut failures = Failures::new();
        let mut invalid = vec![false; group.len()];
        let gate = self.retry_gates.get(table);
        let mut delay = self.group_retry.base_delay.min(self.group_retry.max_delay);
        let mut shutdown = self.shutdown.clone();
        let mut attempt: i64 = 0;
        let mut last_error: Option<String> = None;
        let last: FlushResult = loop {
            let mut turn = None;
            if attempt > 0 || gate.failing.load(Ordering::Relaxed) {
                tokio::select! {
                    t = gate.turn.lock() => {
                        if gate.failing.load(Ordering::Relaxed) {
                            turn = Some(t);
                        }
                    }
                    _ = shutdown.wait_for(|stop| *stop) => {
                        for g in group {
                            failures.insert(g.index, "context canceled".into());
                        }
                        return failures;
                    }
                }
            }
            if attempt > 0 {
                let tables = [table];
                let (ok, suppressed) = self.sampler.allow(&format!("group_retry:{table}"));
                if ok {
                    let suppressed = (suppressed > 0).then_some(suppressed);
                    tracing::warn!(component = COMPONENT, topic = %self.topic, error = %last_error.as_deref().unwrap_or_default(), tables = ?tables, attempt, max_attempts = self.group_retry.max_attempts, delay = nanos(delay), suppressed, "Retrying failed tables with backoff");
                }
                if let Some(g) = group.first() {
                    self.metrics
                        .group_retries
                        .with_label_values(&[event_name_str(&g.event).as_str()])
                        .inc();
                }
                tokio::select! {
                    () = tokio::time::sleep(delay) => {}
                    _ = shutdown.wait_for(|stop| *stop) => {
                        for g in group {
                            failures.insert(g.index, "context canceled".into());
                        }
                        return failures;
                    }
                }
                delay = (delay * 2).min(self.group_retry.max_delay);
            }
            let events: Vec<Arc<DecoratedEvent>> = group
                .iter()
                .zip(&invalid)
                .filter(|(_, invalid)| !**invalid)
                .map(|(g, _)| g.event.clone())
                .collect();
            let result = self
                .writer
                .flush_table_events(TableEvents::from([(table, events)]))
                .await;
            for ev in &result.invalid_events {
                if let Some(i) = group.iter().position(|g| Arc::ptr_eq(&g.event, ev)) {
                    invalid[i] = true;
                }
            }
            let transient = !result.is_ok() && result.any_transient();
            gate.failing.store(transient, Ordering::Relaxed);
            drop(turn);
            if !transient {
                break result;
            }
            if self.group_retry.max_attempts > 0 && attempt >= self.group_retry.max_attempts {
                break result;
            }
            last_error = result.error_message();
            attempt += 1;
            if *shutdown.borrow() {
                for g in group {
                    failures.insert(g.index, "context canceled".into());
                }
                return failures;
            }
        };

        let mut valid = Vec::with_capacity(group.len());
        for (g, invalid) in group.iter().zip(invalid) {
            if !invalid {
                valid.push(g);
                continue;
            }
            let msg = &msgs[g.index];
            let rec = RejectedRecord {
                reason: REJECT_INVALID_EVENT,
                err: "invalid event: permanently unflattenable".into(),
                payload: &msg.payload,
                event_name: event_name_str(&g.event),
                kafka: &msg.kafka,
            };
            if let Err(e) = self.reject_message(&rec).await {
                failures.insert(g.index, e);
            }
        }

        let Some(err) = last.error_message() else {
            return failures;
        };
        if last.is_permanent() {
            for g in valid {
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
            for g in valid {
                failures.insert(g.index, err.clone());
            }
        }
        failures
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

#[cfg(test)]
mod tests {
    use super::*;
    use xatu_clickhouse::config::ClickHouseConfig;
    use xatu_clickhouse::route::Route;

    #[tokio::test]
    async fn batches_retrying_a_refused_table_take_turns() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
            "dsn: clickhouse://default@127.0.0.1:{port}/default\nchgo: {{maxRetries: 0, dialTimeout: 1s}}"
        ))
        .unwrap();
        let metrics = Metrics::new("retry_gate_test");
        let writer_metrics = xatu_clickhouse::telemetry::Metrics::new("xatu", "retry_gate_test");
        let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
        let mut writer = Writer::new(&cfg, writer_metrics.clone()).unwrap();
        writer.register_routes(&routes);
        let (stop, shutdown) = watch::channel(false);
        let output = Arc::new(Output {
            topic: "t".into(),
            encoding: "json".into(),
            router: Arc::new(Engine::new(&routes, &[], None)),
            writer: Arc::new(writer),
            metrics: metrics.clone(),
            reject: None,
            output_batch_count: 1,
            sampler: LogSampler::new(Duration::from_secs(30)),
            group_retry: GroupRetryConfig {
                max_attempts: 0,
                base_delay: Duration::from_millis(20),
                max_delay: Duration::from_millis(20),
            },
            retry_gates: Arc::default(),
            shutdown,
        });
        let batches: Vec<_> = (0..8)
            .map(|offset| {
                let output = output.clone();
                tokio::spawn(async move {
                    let msg = Message::new(
                        br#"{"event":{"name":"BEACON_API_ETH_V1_EVENTS_HEAD_V2","date_time":"2026-01-01T00:00:00Z"},"eth_v1_events_head_v2":{"slot":"7","block":"0x01"}}"#.to_vec(),
                        KafkaMeta { topic: "t".into(), partition: 0, offset },
                    );
                    output.write_batch(&mut [msg]).await
                })
            })
            .collect();
        tokio::time::sleep(Duration::from_secs(1)).await;
        stop.send(true).unwrap();
        for b in batches {
            assert_eq!(b.await.unwrap().len(), 1, "the batch fails with the shutdown");
        }
        let failed_writes = writer_metrics
            .write_errors
            .with_label_values(&["beacon_api_eth_v1_events_head"])
            .get();
        let retries = metrics
            .group_retries
            .with_label_values(&["BEACON_API_ETH_V1_EVENTS_HEAD_V2"])
            .get();
        assert!(retries > 0.0, "the batches retried");
        assert!(
            failed_writes <= 1000.0 / 20.0 + 8.0,
            "{failed_writes} failed writes in 1s: one batch at a time may retry a failing table, every 20ms at most"
        );
    }

    fn unreachable_output(
        routes: &[Arc<dyn Route>],
        subsystem: &'static str,
        max_attempts: i64,
    ) -> (Output, watch::Sender<bool>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
            "dsn: clickhouse://default@127.0.0.1:{port}/default\nchgo: {{maxRetries: 0, dialTimeout: 1s}}"
        ))
        .unwrap();
        let mut writer =
            Writer::new(&cfg, xatu_clickhouse::telemetry::Metrics::new("xatu", subsystem)).unwrap();
        writer.register_routes(routes);
        let (stop, shutdown) = watch::channel(false);
        let output = Output {
            topic: "t".into(),
            encoding: "json".into(),
            router: Arc::new(Engine::new(routes, &[], None)),
            writer: Arc::new(writer),
            metrics: Metrics::new(subsystem),
            reject: None,
            output_batch_count: 0,
            sampler: LogSampler::new(Duration::from_secs(30)),
            group_retry: GroupRetryConfig {
                max_attempts,
                base_delay: Duration::from_millis(1),
                max_delay: Duration::from_millis(1),
            },
            retry_gates: Arc::default(),
            shutdown,
        };
        (output, stop)
    }

    fn messages(payloads: &[&[u8]]) -> Vec<Message> {
        payloads
            .iter()
            .zip(0..)
            .map(|(payload, offset)| {
                Message::new(
                    payload.to_vec(),
                    KafkaMeta {
                        topic: "t".into(),
                        partition: 0,
                        offset,
                    },
                )
            })
            .collect()
    }

    const HEAD: &[u8] = br#"{"event":{"name":"BEACON_API_ETH_V1_EVENTS_HEAD_V2","date_time":"2026-01-01T00:00:00Z"},"eth_v1_events_head_v2":{"slot":"7","block":"0x01"}}"#;

    #[tokio::test]
    async fn an_invalid_event_beside_a_retried_one_is_rejected_once() {
        let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
        let (output, _stop) = unreachable_output(&routes, "invalid_beside_retry_test", 2);
        let mut msgs = messages(&[
            HEAD,
            br#"{"event":{"name":"BEACON_API_ETH_V1_EVENTS_HEAD_V2","date_time":"2026-01-01T00:00:00Z"}}"#,
        ]);

        let failures = output.write_batch(&mut msgs).await;

        assert_eq!(
            failures.keys().copied().collect::<Vec<_>>(),
            [0],
            "only the valid event is replayed: {failures:?}"
        );
        assert_eq!(
            output
                .metrics
                .messages_rejected
                .with_label_values(&[REJECT_INVALID_EVENT])
                .get(),
            1.0
        );
        assert_eq!(
            xatu_clickhouse::telemetry::Metrics::new("xatu", "invalid_beside_retry_test")
                .write_errors
                .with_label_values(&["beacon_api_eth_v1_events_head"])
                .get(),
            1.0 + 3.0,
            "the invalid event is flattened once, the valid one fails each of the three writes"
        );
    }

    struct PanickingRoute;

    struct PanickingBatch;

    impl xatu_clickhouse::route::ColumnarBatch for PanickingBatch {
        fn flatten_to(
            &mut self,
            _event: &DecoratedEvent,
        ) -> Result<(), xatu_clickhouse::route::FlattenError> {
            panic!("flatten panicked");
        }

        fn rows(&self) -> usize {
            0
        }

        fn input(&self) -> Result<clickhouse::native::Block> {
            Err(anyhow!("no input"))
        }

        fn native_input(&self) -> Result<xatu_clickhouse::route::column::NativeBlock> {
            Err(anyhow!("no input"))
        }
    }

    impl Route for PanickingRoute {
        fn event_names(&self) -> &[xatu_proto::xatu::event::Name] {
            &[xatu_proto::xatu::event::Name::BeaconApiEthV1EventsHeadV2]
        }

        fn table_name(&self) -> &'static str {
            "panicking_table"
        }

        fn columns(&self) -> &'static [&'static str] {
            &["slot"]
        }

        fn should_process(&self, _event: &DecoratedEvent) -> bool {
            true
        }

        fn new_batch(&self) -> Box<dyn xatu_clickhouse::route::ColumnarBatch> {
            Box::new(PanickingBatch)
        }
    }

    #[tokio::test]
    async fn a_failed_table_task_never_acknowledges_the_batch() {
        let (output, _stop) = unreachable_output(&[Arc::new(PanickingRoute)], "failed_task_test", 2);

        let failures = output.write_batch(&mut messages(&[HEAD])).await;

        assert_eq!(failures.keys().copied().collect::<Vec<_>>(), [0]);
        assert!(
            failures[&0].contains("flush task failed"),
            "the batch fails with the task failure: {}",
            failures[&0]
        );
    }

    #[derive(Clone, Default)]
    struct TableProbe {
        table: &'static str,
        flattened: Arc<std::sync::atomic::AtomicUsize>,
        refuse: bool,
    }

    struct ProbeBatch {
        probe: TableProbe,
        rows: usize,
    }

    impl xatu_clickhouse::route::ColumnarBatch for ProbeBatch {
        fn flatten_to(
            &mut self,
            _event: &DecoratedEvent,
        ) -> Result<(), xatu_clickhouse::route::FlattenError> {
            self.probe.flattened.fetch_add(1, Ordering::Relaxed);
            if self.probe.refuse {
                self.rows += 1;
            }
            Ok(())
        }

        fn rows(&self) -> usize {
            self.rows
        }

        fn input(&self) -> Result<clickhouse::native::Block> {
            Err(anyhow!("refused"))
        }

        fn native_input(&self) -> Result<xatu_clickhouse::route::column::NativeBlock> {
            Err(anyhow!("refused"))
        }
    }

    impl Route for TableProbe {
        fn event_names(&self) -> &[xatu_proto::xatu::event::Name] {
            &[xatu_proto::xatu::event::Name::BeaconApiEthV1EventsHeadV2]
        }

        fn table_name(&self) -> &'static str {
            self.table
        }

        fn columns(&self) -> &'static [&'static str] {
            &["slot"]
        }

        fn should_process(&self, _event: &DecoratedEvent) -> bool {
            true
        }

        fn new_batch(&self) -> Box<dyn xatu_clickhouse::route::ColumnarBatch> {
            Box::new(ProbeBatch {
                probe: self.clone(),
                rows: 0,
            })
        }
    }

    fn written_and_refused() -> (TableProbe, TableProbe) {
        let written = TableProbe {
            table: "written_table",
            ..TableProbe::default()
        };
        let refused = TableProbe {
            table: "refused_table",
            refuse: true,
            ..TableProbe::default()
        };
        (written, refused)
    }

    #[tokio::test(start_paused = true)]
    async fn a_replayed_message_is_not_written_again_to_a_table_that_took_it() {
        let (written, refused) = written_and_refused();
        let routes: Vec<Arc<dyn Route>> = vec![Arc::new(written.clone()), Arc::new(refused.clone())];
        let (output, _stop) = unreachable_output(&routes, "replay_written_test", 1);
        let mut msgs = messages(&[HEAD]);

        let first = output.write_batch(&mut msgs).await;
        let replay = output.write_batch(&mut msgs).await;

        assert_eq!(first.keys().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(replay.keys().copied().collect::<Vec<_>>(), [0]);
        assert_eq!(
            written.flattened.load(Ordering::Relaxed),
            1,
            "the replay only retries the table that refused the message"
        );
        assert_eq!(refused.flattened.load(Ordering::Relaxed), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn a_table_that_keeps_failing_does_not_hold_back_the_others() {
        let (written, refused) = written_and_refused();
        let routes: Vec<Arc<dyn Route>> = vec![Arc::new(refused), Arc::new(written.clone())];
        let (output, stop) = unreachable_output(&routes, "failing_table_test", 0);
        let output = Arc::new(output);
        let batch = tokio::spawn({
            let output = output.clone();
            async move { output.write_batch(&mut messages(&[HEAD])).await }
        });

        let reached = tokio::time::timeout(Duration::from_secs(60), async {
            while written.flattened.load(Ordering::Relaxed) == 0 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await;
        stop.send(true).unwrap();

        assert!(
            reached.is_ok(),
            "the other table is written while the failing one retries"
        );
        assert_eq!(batch.await.unwrap().keys().copied().collect::<Vec<_>>(), [0]);
    }
}
