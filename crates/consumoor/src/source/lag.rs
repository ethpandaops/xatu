use std::sync::Arc;

use parking_lot::Mutex;
use std::time::Duration;

use rdkafka::consumer::{Consumer, StreamConsumer};
use rdkafka::topic_partition_list::Offset;
use tokio::sync::watch;

use crate::metrics::Metrics;

use super::KafkaContext;

const TIMEOUT: Duration = Duration::from_secs(10);
const COMPONENT: &str = "lag_monitor";
const GROUP_ID_NOT_FOUND: &str = "GROUP_ID_NOT_FOUND: The group id does not exist.";

#[derive(Clone)]
pub struct LagTarget {
    pub topic: String,
    pub group: String,
    pub consumer: Arc<StreamConsumer<KafkaContext>>,
}

fn group_exists(consumer: &StreamConsumer<KafkaContext>, group: &str) -> bool {
    consumer.fetch_group_list(Some(group), TIMEOUT).is_ok_and(|l| {
        l.groups()
            .iter()
            .any(|g| g.name() == group && g.state() != "Dead")
    })
}

fn poll(targets: &[LagTarget], metrics: &Metrics) {
    for t in targets {
        let md = match t.consumer.fetch_metadata(Some(&t.topic), TIMEOUT) {
            Ok(md) => md,
            Err(e) => {
                tracing::warn!(component = COMPONENT, error = %e, "Failed to fetch consumer group lag");
                continue;
            }
        };
        let Some(tmd) = md.topics().first() else {
            continue;
        };
        let mut tpl = rdkafka::TopicPartitionList::new();
        for p in tmd.partitions() {
            tpl.add_partition(&t.topic, p.id());
        }
        let committed = match t.consumer.committed_offsets(tpl, TIMEOUT) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!(component = COMPONENT, error = %e, consumer_group = %t.group, "Error in consumer group lag response");
                continue;
            }
        };
        let none_committed = committed
            .elements()
            .iter()
            .all(|e| !matches!(e.offset(), Offset::Offset(_)));
        if none_committed && !group_exists(&t.consumer, &t.group) {
            tracing::warn!(component = COMPONENT, error = GROUP_ID_NOT_FOUND, consumer_group = %t.group, "Error in consumer group lag response");
            continue;
        }
        for p in tmd.partitions() {
            let (low, high) = match t.consumer.fetch_watermarks(&t.topic, p.id(), TIMEOUT) {
                Ok(w) => w,
                Err(e) => {
                    tracing::warn!(component = COMPONENT, error = %e, topic = %t.topic, partition = p.id(), consumer_group = %t.group, "Error computing lag for partition");
                    continue;
                }
            };
            let committed_offset = committed
                .find_partition(&t.topic, p.id())
                .and_then(|e| match e.offset() {
                    Offset::Offset(o) => Some(o),
                    _ => None,
                })
                .unwrap_or(low);
            let lag = (high - committed_offset).max(0);
            metrics
                .kafka_consumer_lag
                .with_label_values(&[t.topic.as_str(), &p.id().to_string(), t.group.as_str()])
                .set(lag as f64);
        }
    }
}

/// The streams the lag monitor polls; streams started later are added to it.
pub type LagTargets = Arc<Mutex<Vec<LagTarget>>>;

pub async fn run(
    targets: LagTargets,
    interval: Duration,
    metrics: Arc<Metrics>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ticker = tokio::time::interval(interval);
    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = shutdown.wait_for(|stop| *stop) => return,
        }
        let t = targets.lock().clone();
        let m = metrics.clone();
        tokio::select! {
            _ = tokio::task::spawn_blocking(move || poll(&t, &m)) => {}
            _ = shutdown.wait_for(|stop| *stop) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use rdkafka::config::FromClientConfigAndContext as _;

    use super::*;
    use crate::config::KafkaConfig;

    #[tokio::test]
    async fn shutdown_does_not_wait_for_a_poll_of_a_silent_broker() {
        let broker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = KafkaConfig {
            brokers: vec![broker.local_addr().unwrap().to_string()],
            ..KafkaConfig::default()
        };
        let (mut client, context) = super::super::base_client_config(&cfg).unwrap();
        client.set("group.id", "lag_shutdown_test");
        let consumer = StreamConsumer::from_config_and_context(&client, context).unwrap();
        let targets = LagTargets::default();
        targets.lock().push(LagTarget {
            topic: "t".into(),
            group: "lag_shutdown_test".into(),
            consumer: Arc::new(consumer),
        });
        let (stop, shutdown) = watch::channel(false);
        let monitor = tokio::spawn(run(
            targets,
            Duration::from_secs(3600),
            Metrics::new("lag_shutdown_test"),
            shutdown,
        ));
        tokio::time::sleep(Duration::from_millis(200)).await;

        stop.send(true).unwrap();

        assert!(
            tokio::time::timeout(Duration::from_secs(2), monitor)
                .await
                .is_ok(),
            "the lag monitor stops without waiting out the {TIMEOUT:?} Kafka request timeout"
        );
    }
}
