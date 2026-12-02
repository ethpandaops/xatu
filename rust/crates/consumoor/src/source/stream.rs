use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex};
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

#[derive(Default)]
struct PartitionState {
    pending: BTreeSet<i64>,
    max_seen: i64,
    stored: i64,
}

#[derive(Default)]
struct Checkpointer {
    partitions: BTreeMap<i32, PartitionState>,
}

impl Checkpointer {
    fn track(&mut self, msgs: &[Message]) {
        for m in msgs {
            let p = self
                .partitions
                .entry(m.kafka.partition)
                .or_insert_with(|| PartitionState {
                    pending: BTreeSet::new(),
                    max_seen: -1,
                    stored: m.kafka.offset,
                });
            p.pending.insert(m.kafka.offset);
            p.max_seen = p.max_seen.max(m.kafka.offset);
        }
    }

    fn ack(&mut self, msgs: &[Message]) -> Vec<(i32, i64)> {
        let mut touched = BTreeSet::new();
        for m in msgs {
            if let Some(p) = self.partitions.get_mut(&m.kafka.partition) {
                p.pending.remove(&m.kafka.offset);
                touched.insert(m.kafka.partition);
            }
        }
        let mut out = Vec::new();
        for pid in touched {
            if let Some(p) = self.partitions.get_mut(&pid) {
                let next = p.pending.first().copied().unwrap_or(p.max_seen + 1);
                if next > p.stored {
                    p.stored = next;
                    out.push((pid, next));
                }
            }
        }
        out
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
            // franz-go, which Go consumoor uses, only offers cooperative-sticky; a member offering librdkafka's
            // default range,roundrobin cannot join a group that still has Go members.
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
        stash: &mut Vec<Message>,
    ) -> Result<Option<Vec<Message>>> {
        let count = usize::try_from(self.cfg.output_batch_count).unwrap_or(0);
        let period = self.cfg.output_batch_period.get();
        let max = match (count, period.is_zero()) {
            (0, true) => 1,
            (0, false) => usize::MAX,
            (n, _) => n,
        };
        let mut batch: Vec<Message> = stash.drain(..stash.len().min(max)).collect();
        while batch.is_empty() {
            let first = tokio::select! {
                r = self.consumer.recv() => r,
                _ = shutdown.changed() => return Ok(None),
            };
            match first {
                Ok(m) => {
                    batch.push(to_message(&m));
                    break;
                }
                Err(e) => {
                    tracing::debug!(topic = %self.topic, error = %e, "Kafka receive error");
                    tokio::select! {
                        () = tokio::time::sleep(Duration::from_millis(100)) => {}
                        _ = shutdown.changed() => return Ok(None),
                    }
                }
            }
        }
        let deadline = if period.is_zero() {
            None
        } else {
            Some(Instant::now() + period)
        };
        while batch.len() < max {
            let recv = self.consumer.recv();
            let msg = if let Some(d) = deadline {
                tokio::select! {
                    r = recv => r,
                    () = tokio::time::sleep_until(d) => break,
                    _ = shutdown.changed() => break,
                }
            } else {
                tokio::select! {
                    r = recv => r,
                    _ = shutdown.changed() => break,
                }
            };
            match msg {
                Ok(m) => batch.push(to_message(&m)),
                Err(e) => {
                    tracing::debug!(topic = %self.topic, error = %e, "Kafka receive error");
                    break;
                }
            }
        }
        Ok(Some(batch))
    }

    // librdkafka restarts a partition from its committed offset whenever it is assigned again, so messages of a
    // partition revoked since they were fetched are consumed again by whichever member owns it now.
    fn retain_assigned(&self, mut batch: Vec<Message>) -> Vec<Message> {
        let Ok(assignment) = self.consumer.assignment() else {
            return batch;
        };
        let assigned: BTreeSet<i32> = assignment
            .elements_for_topic(&self.topic)
            .iter()
            .map(rdkafka::topic_partition_list::TopicPartitionListElem::partition)
            .collect();
        batch.retain(|m| assigned.contains(&m.kafka.partition));
        batch
    }

    fn store(&self, offsets: &[(i32, i64)]) {
        if offsets.is_empty() {
            return;
        }
        let mut tpl = TopicPartitionList::new();
        for (pid, off) in offsets {
            if let Err(e) = tpl.add_partition_offset(&self.topic, *pid, Offset::Offset(*off)) {
                tracing::warn!(error = %e, "building offset list");
            }
        }
        if let Err(e) = self.consumer.store_offsets(&tpl) {
            tracing::debug!(topic = %self.topic, error = %e, "Failed to store offsets (partition revoked?)");
        }
    }

    pub async fn run(self: Arc<Self>, mut shutdown: watch::Receiver<bool>) -> Result<()> {
        let max_in_flight = usize::try_from(self.cfg.max_in_flight).unwrap_or(1).max(1);
        let sem = Arc::new(Semaphore::new(max_in_flight));
        let checkpoint = Arc::new(Mutex::new(Checkpointer::default()));
        let mut stash = Vec::new();
        let mut in_flight = JoinSet::new();
        loop {
            if *shutdown.borrow() {
                break;
            }
            let Some(batch) = self.next_batch(&mut shutdown, &mut stash).await? else {
                break;
            };
            let permit = if let Ok(p) = sem.clone().try_acquire_owned() {
                p
            } else {
                tokio::select! {
                    p = self.polled_while(sem.clone().acquire_owned(), &mut stash) => p?,
                    _ = shutdown.changed() => break,
                }
            };
            let batch = self.retain_assigned(batch);
            if batch.is_empty() {
                continue;
            }
            checkpoint
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .track(&batch);
            let this = self.clone();
            let checkpoint = checkpoint.clone();
            let shutdown_rx = shutdown.clone();
            while in_flight.try_join_next().is_some() {}
            in_flight.spawn(async move {
                let _permit = permit;
                if this.process_with_replay(&batch, shutdown_rx).await {
                    let offsets = checkpoint
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .ack(&batch);
                    this.store(&offsets);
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
    async fn polled_while<T>(&self, fut: impl Future<Output = T>, stash: &mut Vec<Message>) -> T {
        let mut fut = pin!(fut);
        self.set_paused(true, None);
        let out = loop {
            tokio::select! {
                out = &mut fut => break out,
                r = self.consumer.recv() => match r {
                    Ok(m) => {
                        let msg = to_message(&m);
                        drop(m);
                        self.set_paused(true, Some(msg.kafka.partition));
                        stash.push(msg);
                    }
                    Err(e) => {
                        tracing::debug!(topic = %self.topic, error = %e, "Kafka receive error");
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

    async fn process_with_replay(&self, batch: &[Message], shutdown: watch::Receiver<bool>) -> bool {
        let mut pending: Vec<&Message> = batch.iter().collect();
        let mut delay = Duration::from_millis(100);
        loop {
            let owned: Vec<Message> = pending
                .iter()
                .map(|m| Message {
                    payload: m.payload.clone(),
                    kafka: m.kafka.clone(),
                })
                .collect();
            let msgs: &[Message] = if pending.len() == batch.len() {
                batch
            } else {
                &owned
            };
            let failures = self.output.write_batch(msgs).await;
            if failures.is_empty() {
                return true;
            }
            if let Some(err) = failures.values().next() {
                tracing::error!(topic = %self.topic, failed = failures.len(), error = %err, "Batch write failed; replaying nacked messages");
            }
            pending = failures.keys().map(|i| pending[*i]).collect();
            if *shutdown.borrow() {
                return false;
            }
            let mut sd = shutdown.clone();
            tokio::select! {
                () = tokio::time::sleep(delay) => {}
                _ = sd.changed() => return false,
            }
            delay = (delay * 2).min(Duration::from_secs(5));
        }
    }
}

fn to_message(m: &rdkafka::message::BorrowedMessage<'_>) -> Message {
    Message {
        payload: m.payload().map_or_default(<[u8]>::to_vec),
        kafka: KafkaMeta {
            topic: m.topic().to_string(),
            partition: m.partition(),
            offset: m.offset(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(p: i32, o: i64) -> Message {
        Message {
            payload: Vec::new(),
            kafka: KafkaMeta {
                topic: "t".into(),
                partition: p,
                offset: o,
            },
        }
    }

    #[test]
    fn checkpoint_only_advances_contiguously() {
        let mut c = Checkpointer::default();
        let a = vec![msg(0, 0), msg(0, 1)];
        let b = vec![msg(0, 2), msg(0, 3)];
        c.track(&a);
        c.track(&b);
        assert_eq!(c.ack(&b), [] as [(i32, i64); 0]);
        assert_eq!(c.ack(&a), vec![(0, 4)]);
    }
}
