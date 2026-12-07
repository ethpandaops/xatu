use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow};
use rdkafka::Message as _;
use rdkafka::consumer::{CommitMode, Consumer, StreamConsumer};
use rdkafka::topic_partition_list::{Offset, TopicPartitionList};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::dlq::KafkaMeta;
use super::output::{Message, Output};
use super::{KafkaContext, base_client_config};
use crate::config::KafkaConfig;

const FETCH_QUEUE_BACKOFF_MS: &str = "10";

struct PartitionState {
    owner: u64,
    pending: BTreeSet<i64>,
    max_seen: i64,
    stored: Option<i64>,
}

#[derive(Default)]
pub(super) struct Checkpointer {
    ownership: u64,
    partitions: BTreeMap<i32, PartitionState>,
}

struct Fetched {
    ownership: u64,
    message: Message,
}

struct Tracked {
    messages: Vec<Message>,
    owners: BTreeMap<i32, u64>,
}

impl Checkpointer {
    pub(super) fn assign(&mut self, partitions: impl IntoIterator<Item = i32>) {
        self.ownership += 1;
        for partition in partitions {
            self.partitions.insert(
                partition,
                PartitionState {
                    owner: self.ownership,
                    pending: BTreeSet::new(),
                    max_seen: -1,
                    stored: None,
                },
            );
        }
    }

    pub(super) fn revoke(&mut self, partitions: impl IntoIterator<Item = i32>) {
        for partition in partitions {
            self.partitions.remove(&partition);
        }
    }

    fn fetched(&self, message: Message) -> Fetched {
        Fetched {
            ownership: self.ownership,
            message,
        }
    }

    // librdkafka restarts a partition from its committed offset whenever it is assigned again, so messages of a
    // partition revoked since they were fetched are consumed again by whichever member owns it now.
    fn track(&mut self, batch: Vec<Fetched>) -> Tracked {
        let mut tracked = Tracked {
            messages: Vec::with_capacity(batch.len()),
            owners: BTreeMap::new(),
        };
        for Fetched { ownership, message } in batch {
            let Some(p) = self.partitions.get_mut(&message.kafka.partition) else {
                continue;
            };
            if p.owner > ownership {
                continue;
            }
            p.pending.insert(message.kafka.offset);
            p.max_seen = p.max_seen.max(message.kafka.offset);
            p.stored.get_or_insert(message.kafka.offset);
            tracked.owners.insert(message.kafka.partition, p.owner);
            tracked.messages.push(message);
        }
        tracked
    }

    fn owned(&mut self, tracked: &Tracked, partition: i32) -> Option<&mut PartitionState> {
        let owner = tracked.owners.get(&partition)?;
        self.partitions.get_mut(&partition).filter(|p| p.owner == *owner)
    }

    fn ack(&mut self, tracked: &Tracked) -> Vec<(i32, i64)> {
        for m in &tracked.messages {
            if let Some(p) = self.owned(tracked, m.kafka.partition) {
                p.pending.remove(&m.kafka.offset);
            }
        }
        let mut out = Vec::new();
        for &partition in tracked.owners.keys() {
            if let Some(p) = self.owned(tracked, partition) {
                let next = p.pending.first().copied().unwrap_or(p.max_seen + 1);
                if p.stored.is_none_or(|stored| next > stored) {
                    out.push((partition, next));
                }
            }
        }
        out
    }

    fn stored(&mut self, tracked: &Tracked, partition: i32, offset: i64) {
        if let Some(p) = self.owned(tracked, partition) {
            p.stored = Some(offset);
        }
    }
}

pub struct TopicStream {
    pub topic: String,
    pub group: String,
    pub consumer: Arc<StreamConsumer<KafkaContext>>,
    cfg: KafkaConfig,
    output: Arc<Output>,
}

impl TopicStream {
    pub fn new(topic: &str, cfg: KafkaConfig, start_offset: &str, output: Arc<Output>) -> Result<Self> {
        let group = format!("{}-{topic}", cfg.consumer_group);
        let (mut c, context) = base_client_config(&cfg)?;
        let session_timeout_ms = u128::try_from(cfg.session_timeout_ms).unwrap_or(0);
        c.set("group.id", &group)
            // Existing consumer groups use cooperative-sticky only; a member offering librdkafka's default
            // range,roundrobin cannot join them.
            .set("partition.assignment.strategy", "cooperative-sticky")
            .set("enable.auto.commit", "true")
            .set("enable.auto.offset.store", "false")
            .set(
                "auto.commit.interval.ms",
                cfg.commit_interval.get().as_millis().max(1).to_string(),
            )
            .set("auto.offset.reset", start_offset)
            .set("fetch.min.bytes", cfg.fetch_min_bytes.to_string())
            .set("fetch.wait.max.ms", cfg.fetch_wait_max_ms.to_string())
            .set(
                "max.partition.fetch.bytes",
                cfg.max_partition_fetch_bytes.to_string(),
            )
            .set("fetch.max.bytes", cfg.fetch_max_bytes.to_string())
            .set(
                "queued.max.messages.kbytes",
                (cfg.max_partition_fetch_bytes / 1024).max(1024).to_string(),
            )
            // librdkafka pauses fetching for fetch.queue.backoff.ms (default 1s) whenever the
            // prefetch queue above is full, which caps live consumption per topic.
            .set("fetch.queue.backoff.ms", FETCH_QUEUE_BACKOFF_MS)
            .set("session.timeout.ms", cfg.session_timeout_ms.to_string())
            .set(
                "heartbeat.interval.ms",
                (cfg.session_timeout_ms / 10).max(1).to_string(),
            )
            // librdkafka sends max.poll.interval.ms as the JoinGroup rebalance timeout and
            // requires it to be at least session.timeout.ms.
            .set(
                "max.poll.interval.ms",
                cfg.rebalance_timeout
                    .get()
                    .as_millis()
                    .max(session_timeout_ms)
                    .to_string(),
            )
            .set("enable.partition.eof", "false");
        if !cfg.topic_refresh_interval.get().is_zero() {
            c.set(
                "topic.metadata.refresh.interval.ms",
                cfg.topic_refresh_interval.get().as_millis().to_string(),
            );
        }
        let consumer: StreamConsumer<KafkaContext> = c
            .create_with_context(context)
            .map_err(|e| anyhow!("creating kafka consumer for topic {topic:?}: {e}"))?;
        consumer
            .subscribe(&[topic])
            .map_err(|e| anyhow!("subscribing to topic {topic:?}: {e}"))?;
        Ok(Self {
            topic: topic.to_string(),
            group,
            consumer: Arc::new(consumer),
            cfg,
            output,
        })
    }

    async fn next_batch(
        &self,
        shutdown: &mut watch::Receiver<bool>,
        stash: &mut Vec<Fetched>,
        last_flush: &mut Instant,
    ) -> Result<Option<Vec<Fetched>>> {
        let count = usize::try_from(self.cfg.output_batch_count).unwrap_or(0);
        let period = self.cfg.output_batch_period.get();
        let max = match (count, period.is_zero()) {
            (0, true) => 1,
            (0, false) => usize::MAX,
            (n, _) => n,
        };
        let mut batch: Vec<Fetched> = stash.drain(..stash.len().min(max)).collect();
        while batch.is_empty() {
            let first = tokio::select! {
                r = self.consumer.recv() => r,
                _ = shutdown.wait_for(|stop| *stop) => return Ok(None),
            };
            match first {
                Ok(m) => {
                    batch.push(self.fetched(&m));
                    break;
                }
                Err(e) => {
                    tracing::warn!(topic = %self.topic, error = %e, "Kafka receive error");
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_millis(100)) => {}
                        _ = shutdown.wait_for(|stop| *stop) => return Ok(None),
                    }
                }
            }
        }
        let deadline = (!period.is_zero()).then(|| next_period_end(*last_flush, period));
        while batch.len() < max {
            let msg = tokio::select! {
                r = self.consumer.recv() => r,
                () = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => break,
                _ = shutdown.wait_for(|stop| *stop) => break,
            };
            match msg {
                Ok(m) => batch.push(self.fetched(&m)),
                Err(e) => {
                    tracing::warn!(topic = %self.topic, error = %e, "Kafka receive error");
                    break;
                }
            }
        }
        *last_flush = Instant::now();
        Ok(Some(batch))
    }

    fn checkpoint(&self) -> MutexGuard<'_, Checkpointer> {
        self.consumer
            .context()
            .checkpoint
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn fetched(&self, m: &rdkafka::message::BorrowedMessage<'_>) -> Fetched {
        self.checkpoint().fetched(to_message(m))
    }

    fn store(&self, tracked: &Tracked) {
        let mut checkpoint = self.checkpoint();
        for (partition, offset) in checkpoint.ack(tracked) {
            let mut tpl = TopicPartitionList::new();
            let stored = tpl
                .add_partition_offset(&self.topic, partition, Offset::Offset(offset))
                .and_then(|()| self.consumer.store_offsets(&tpl));
            match stored {
                Ok(()) => checkpoint.stored(tracked, partition, offset),
                Err(e) => {
                    tracing::debug!(topic = %self.topic, error = %e, "Failed to store offsets (partition revoked?)");
                }
            }
        }
    }

    pub async fn run(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        let max_in_flight = usize::try_from(self.cfg.max_in_flight).unwrap_or(1).max(1);
        let sem = Arc::new(Semaphore::new(max_in_flight));
        let mut stash = Vec::new();
        let mut last_flush = Instant::now();
        let mut in_flight = JoinSet::new();
        loop {
            if *shutdown.borrow() {
                break;
            }
            let Some(batch) = self
                .next_batch(&mut shutdown, &mut stash, &mut last_flush)
                .await?
            else {
                break;
            };
            let permit = if let Ok(p) = sem.clone().try_acquire_owned() {
                p
            } else {
                tokio::select! {
                    p = self.polled_while(sem.clone().acquire_owned(), &mut stash) => p?,
                    _ = shutdown.wait_for(|stop| *stop) => break,
                }
            };
            let mut tracked = self.checkpoint().track(batch);
            if tracked.messages.is_empty() {
                continue;
            }
            let this = self.clone();
            let shutdown_rx = shutdown.clone();
            while in_flight.try_join_next().is_some() {}
            in_flight.spawn(async move {
                let _permit = permit;
                if this.process_with_replay(&mut tracked.messages, shutdown_rx).await {
                    this.store(&tracked);
                }
            });
        }
        let drained = tokio::time::timeout(
            self.cfg.shutdown_timeout.get() / 2,
            self.polled_while(
                sem.acquire_many(u32::try_from(max_in_flight).unwrap_or(u32::MAX)),
                &mut stash,
            ),
        )
        .await;
        if drained.is_err() {
            tracing::warn!(topic = %self.topic, "Timed out waiting for in-flight batches during shutdown");
            in_flight.abort_all();
            while in_flight.join_next().await.is_some() {}
        }
        let consumer = self.consumer.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(e) = consumer.commit_consumer_state(CommitMode::Sync) {
                tracing::debug!(error = %e, "final offset commit");
            }
            consumer.unsubscribe();
        })
        .await;
        Ok(())
    }

    // Keeps polling while waiting, so a stalled output does not exceed `max.poll.interval.ms` and drop the
    // consumer from its group.
    async fn polled_while<T>(&self, fut: impl Future<Output = T>, stash: &mut Vec<Fetched>) -> T {
        let mut fut = pin!(fut);
        self.set_paused(true, None);
        let out = loop {
            tokio::select! {
                out = &mut fut => break out,
                r = self.consumer.recv() => match r {
                    Ok(m) => {
                        let fetched = self.fetched(&m);
                        drop(m);
                        self.set_paused(true, Some(fetched.message.kafka.partition));
                        stash.push(fetched);
                    }
                    Err(e) => {
                        tracing::warn!(topic = %self.topic, error = %e, "Kafka receive error");
                        tokio::select! {
                            out = &mut fut => break out,
                            () = tokio::time::sleep(Duration::from_millis(100)) => {}
                        }
                    }
                },
            }
        };
        self.set_paused(false, None);
        out
    }

    fn set_paused(&self, paused: bool, partition: Option<i32>) {
        let tpl = match partition {
            Some(p) => {
                let mut tpl = TopicPartitionList::new();
                tpl.add_partition(&self.topic, p);
                tpl
            }
            None => match self.consumer.assignment() {
                Ok(tpl) => tpl,
                Err(e) => {
                    tracing::debug!(topic = %self.topic, error = %e, "Failed to read partition assignment");
                    return;
                }
            },
        };
        if tpl.count() == 0 {
            return;
        }
        let res = if paused {
            self.consumer.pause(&tpl)
        } else {
            self.consumer.resume(&tpl)
        };
        if let Err(e) = res {
            tracing::debug!(topic = %self.topic, paused, error = %e, "Failed to pause or resume partitions");
        }
    }

    async fn process_with_replay(&self, batch: &mut [Message], shutdown: watch::Receiver<bool>) -> bool {
        let mut failures = self.output.write_batch(batch).await;
        let mut pending: Vec<Message> = failures.keys().map(|i| batch[*i].clone()).collect();
        let mut delay = Duration::from_millis(100);
        loop {
            let Some(err) = failures.values().next() else {
                return true;
            };
            tracing::error!(topic = %self.topic, failed = failures.len(), error = %err, "Batch write failed; replaying nacked messages");
            if *shutdown.borrow() {
                return false;
            }
            let mut sd = shutdown.clone();
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                _ = sd.wait_for(|stop| *stop) => return false,
            }
            delay = (delay * 2).min(Duration::from_secs(5));
            failures = self.output.write_batch(&mut pending).await;
            pending = pending
                .into_iter()
                .enumerate()
                .filter_map(|(i, m)| failures.contains_key(&i).then_some(m))
                .collect();
        }
    }
}

fn next_period_end(last_flush: Instant, period: Duration) -> Instant {
    let now = Instant::now();
    let into_period = now.saturating_duration_since(last_flush).as_nanos() % period.as_nanos();
    now + period.saturating_sub(Duration::from_nanos(into_period as u64))
}

fn to_message(m: &rdkafka::message::BorrowedMessage<'_>) -> Message {
    Message::new(
        m.payload().map_or_default(<[u8]>::to_vec),
        KafkaMeta {
            topic: m.topic().to_string(),
            partition: m.partition(),
            offset: m.offset(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fetch(c: &Checkpointer, p: i32, o: i64) -> Fetched {
        c.fetched(Message::new(
            Vec::new(),
            KafkaMeta {
                topic: "t".into(),
                partition: p,
                offset: o,
            },
        ))
    }

    fn offsets(tracked: &Tracked) -> Vec<(i32, i64)> {
        tracked
            .messages
            .iter()
            .map(|m| (m.kafka.partition, m.kafka.offset))
            .collect()
    }

    #[test]
    fn checkpoint_only_advances_contiguously() {
        let mut c = Checkpointer::default();
        c.assign([0]);
        let a = c.track(vec![fetch(&c, 0, 0), fetch(&c, 0, 1)]);
        let b = c.track(vec![fetch(&c, 0, 2), fetch(&c, 0, 3)]);
        assert_eq!(c.ack(&b), []);
        assert_eq!(c.ack(&a), [(0, 4)]);
    }

    #[test]
    fn work_from_an_earlier_assignment_never_moves_offsets() {
        let mut c = Checkpointer::default();
        c.assign([0, 1]);
        let held = c.track(vec![fetch(&c, 0, 10), fetch(&c, 0, 11), fetch(&c, 1, 5)]);
        let fetched_before_revoke = fetch(&c, 0, 12);
        c.revoke([0]);
        c.assign([0]);

        assert_eq!(
            c.ack(&held),
            [(1, 6)],
            "the held batch moves only the partition it still owns"
        );
        let replay = c.track(vec![fetched_before_revoke, fetch(&c, 0, 500), fetch(&c, 0, 501)]);
        assert_eq!(offsets(&replay), [(0, 500), (0, 501)]);
        assert_eq!(c.ack(&replay), [(0, 502)]);
    }

    #[test]
    fn an_offset_kafka_refused_is_proposed_again() {
        let mut c = Checkpointer::default();
        c.assign([0]);
        let first = c.track(vec![fetch(&c, 0, 0), fetch(&c, 0, 1)]);
        assert_eq!(c.ack(&first), [(0, 2)]);

        c.revoke([0]);
        c.assign([0]);
        let replay = c.track(vec![fetch(&c, 0, 0), fetch(&c, 0, 1)]);
        assert_eq!(
            c.ack(&replay),
            [(0, 2)],
            "a replay up to the offset whose store failed stores it again"
        );

        c.stored(&replay, 0, 2);
        let slow = c.track(vec![fetch(&c, 0, 2), fetch(&c, 0, 3)]);
        let fast = c.track(vec![fetch(&c, 0, 4)]);
        assert_eq!(c.ack(&fast), [], "offset 2 is stored already");
        assert_eq!(c.ack(&slow), [(0, 5)]);
    }

    #[derive(Clone)]
    struct CountingRoute {
        table: &'static str,
        flushes: Arc<std::sync::atomic::AtomicUsize>,
        refused_flushes: usize,
    }

    struct CountingBatch {
        rows: usize,
    }

    impl xatu_clickhouse::route::ColumnarBatch for CountingBatch {
        fn flatten_to(
            &mut self,
            _event: &xatu_proto::xatu::DecoratedEvent,
        ) -> Result<(), xatu_clickhouse::route::FlattenError> {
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

    impl xatu_clickhouse::route::Route for CountingRoute {
        fn event_names(&self) -> &[xatu_proto::xatu::event::Name] {
            &[xatu_proto::xatu::event::Name::BeaconApiEthV1EventsHeadV2]
        }

        fn table_name(&self) -> &'static str {
            self.table
        }

        fn columns(&self) -> &'static [&'static str] {
            &["slot"]
        }

        fn should_process(&self, _event: &xatu_proto::xatu::DecoratedEvent) -> bool {
            true
        }

        fn new_batch(&self) -> Box<dyn xatu_clickhouse::route::ColumnarBatch> {
            let n = self.flushes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Box::new(CountingBatch {
                rows: usize::from(n < self.refused_flushes),
            })
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_replay_writes_only_the_tables_that_refused_the_message() {
        let written = CountingRoute {
            table: "written_table",
            flushes: Arc::default(),
            refused_flushes: 0,
        };
        let flaky = CountingRoute {
            table: "flaky_table",
            flushes: Arc::default(),
            refused_flushes: 2,
        };
        let routes: Vec<Arc<dyn xatu_clickhouse::route::Route>> =
            vec![Arc::new(written.clone()), Arc::new(flaky.clone())];
        let (_stop, shutdown) = watch::channel(false);
        let (output, unused) = output(&routes, &shutdown, "replay_stream_test");
        let cfg = KafkaConfig {
            brokers: vec![format!("127.0.0.1:{}", unused.port())],
            ..KafkaConfig::default()
        };
        let stream = TopicStream::new("t", cfg, "earliest", output).unwrap();
        let mut batch = vec![Message::new(
            br#"{"event":{"name":"BEACON_API_ETH_V1_EVENTS_HEAD_V2","date_time":"2026-01-01T00:00:00Z"},"eth_v1_events_head_v2":{"slot":"7","block":"0x01"}}"#.to_vec(),
            KafkaMeta {
                topic: "t".into(),
                partition: 0,
                offset: 0,
            },
        )];

        assert!(
            stream.process_with_replay(&mut batch, shutdown).await,
            "the replay writes the batch"
        );
        assert_eq!(
            flaky.flushes.load(std::sync::atomic::Ordering::Relaxed),
            3,
            "the flaky table refuses both flushes of the first write and takes the replay"
        );
        assert_eq!(
            written.flushes.load(std::sync::atomic::Ordering::Relaxed),
            1,
            "the replay does not write the message again to the table that took it"
        );
    }

    fn output(
        routes: &[Arc<dyn xatu_clickhouse::route::Route>],
        shutdown: &watch::Receiver<bool>,
        name: &'static str,
    ) -> (Arc<Output>, xatu_testutil::RefusedPort) {
        let unused = xatu_testutil::RefusedPort::bind().unwrap();
        let address = format!("127.0.0.1:{}", unused.port());
        let clickhouse: xatu_clickhouse::config::ClickHouseConfig = serde_yaml::from_str(&format!(
            "dsn: clickhouse://default@{address}/default\nwriter: {{maxRetries: 0}}"
        ))
        .unwrap();
        let mut writer = xatu_clickhouse::Writer::new(
            &clickhouse,
            xatu_clickhouse::telemetry::Metrics::new("xatu", name),
        )
        .unwrap();
        writer.register_routes(routes);
        let output = Arc::new(Output {
            topic: "t".into(),
            encoding: "json".into(),
            router: Arc::new(xatu_clickhouse::router::Engine::new(routes, &[], None)),
            writer: Arc::new(writer),
            metrics: crate::metrics::Metrics::new(name),
            reject: None,
            output_batch_count: 0,
            sampler: xatu_clickhouse::telemetry::LogSampler::new(Duration::from_secs(30)),
            group_retry: super::super::output::GroupRetryConfig {
                max_attempts: 1,
                base_delay: Duration::from_millis(1),
                max_delay: Duration::from_millis(1),
            },
            retry_gates: Arc::default(),
            shutdown: shutdown.clone(),
        });
        (output, unused)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_batch_period_runs_from_the_previous_flush() {
        use rdkafka::{
            ClientConfig,
            mocking::MockCluster,
            producer::{FutureProducer, FutureRecord},
        };

        let cluster = MockCluster::new(1).unwrap();
        cluster.create_topic("t", 1, 1).unwrap();
        let producer: FutureProducer = ClientConfig::new()
            .set("bootstrap.servers", cluster.bootstrap_servers())
            .set("linger.ms", "0")
            .create()
            .unwrap();
        let produce = |payload: &'static str| {
            let producer = producer.clone();
            async move {
                producer
                    .send(FutureRecord::<(), _>::to("t").payload(payload), Duration::ZERO)
                    .await
                    .unwrap();
            }
        };
        let (_stop, mut shutdown) = watch::channel(false);
        let (output, _) = output(&[], &shutdown, "batch_period_stream_test");
        let period = Duration::from_secs(3);
        let cfg = KafkaConfig {
            brokers: vec![cluster.bootstrap_servers()],
            consumer_group: "batch-period".into(),
            output_batch_count: 0,
            output_batch_period: period.into(),
            ..KafkaConfig::default()
        };
        let stream = TopicStream::new("t", cfg, "earliest", output).unwrap();
        let (mut stash, mut last_flush) = (Vec::new(), Instant::now());

        produce("first").await;
        let first = stream
            .next_batch(&mut shutdown, &mut stash, &mut last_flush)
            .await
            .unwrap()
            .unwrap();
        let flushed = Instant::now();
        tokio::time::sleep(period / 3).await;
        produce("second").await;
        let second = stream
            .next_batch(&mut shutdown, &mut stash, &mut last_flush)
            .await
            .unwrap()
            .unwrap();
        let since_flush = flushed.elapsed();

        assert_eq!((first.len(), second.len()), (1, 1));
        assert!(
            since_flush < period + period / 6,
            "the second batch flushed {since_flush:?} after the first, with a period of {period:?}"
        );
    }
}
