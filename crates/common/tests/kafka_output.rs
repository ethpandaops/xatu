use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

use rdkafka::{
    ClientConfig, Message, Offset, TopicPartitionList,
    consumer::{BaseConsumer, Consumer},
    mocking::MockCluster,
};
use xatu_common::{
    filter::EventFilterConfig,
    output::{
        Sink,
        kafka::{self, Encoding, ProducerConfig},
    },
    processor::ShippingMethod,
};
use xatu_proto::xatu::{DecoratedEvent, Event};

#[tokio::test(flavor = "multi_thread")]
async fn events_without_an_id_are_produced_without_a_key_and_spread_over_partitions() {
    let partitions = 12;
    let cluster = MockCluster::new(1).unwrap();
    cluster.create_topic("events", partitions, 1).unwrap();
    let sink = kafka::new(
        "keys",
        kafka::Config {
            producer: ProducerConfig {
                brokers: cluster.bootstrap_servers(),
                flush_frequency: Duration::from_millis(5),
                encoding: Encoding::Protobuf,
                ..ProducerConfig::default()
            },
            topic: "events".into(),
            ..kafka::Config::default()
        },
        &EventFilterConfig::default(),
        ShippingMethod::Sync,
    )
    .unwrap();
    sink.start().await.unwrap();
    let event = |id: &str| {
        Arc::new(DecoratedEvent {
            event: Some(Event {
                id: id.into(),
                ..Event::default()
            }),
            ..DecoratedEvent::default()
        })
    };
    let rounds = 30;
    for _ in 0..rounds {
        sink.handle_new_decorated_events((0..10).map(|_| event("")).collect())
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    sink.handle_new_decorated_event(event("keyed")).await.unwrap();
    sink.stop().await.unwrap();

    let consumer: BaseConsumer = ClientConfig::new()
        .set("bootstrap.servers", cluster.bootstrap_servers())
        .set("group.id", "keys")
        .create()
        .unwrap();
    let mut assignment = TopicPartitionList::new();
    for p in 0..partitions {
        assignment
            .add_partition_offset("events", p, Offset::Beginning)
            .unwrap();
    }
    consumer.assign(&assignment).unwrap();
    let total = rounds * 10 + 1;
    let mut keys = Vec::new();
    let mut unkeyed_partitions = HashSet::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while keys.len() < total && Instant::now() < deadline {
        if let Some(message) = consumer.poll(Duration::from_millis(100)) {
            let message = message.unwrap();
            if message.key().is_none() {
                unkeyed_partitions.insert(message.partition());
            }
            keys.push(message.key().map(<[u8]>::to_vec));
        }
    }

    assert_eq!(keys.len(), total);
    assert_eq!(keys.iter().filter(|k| k.is_none()).count(), total - 1);
    assert!(keys.contains(&Some(b"keyed".to_vec())));
    assert!(
        unkeyed_partitions.len() > 1,
        "events without an id all went to partitions {unkeyed_partitions:?}"
    );
}
