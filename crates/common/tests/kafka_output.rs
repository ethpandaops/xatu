use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use rdkafka::mocking::MockCluster;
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
async fn a_few_events_spread_over_partitions_are_not_held_for_the_flush_frequency() {
    let cluster = MockCluster::new(1).unwrap();
    cluster.create_topic("events", 24, 1).unwrap();
    let flush_frequency = Duration::from_secs(10);
    let sink = kafka::new(
        "low-volume",
        kafka::Config {
            producer: ProducerConfig {
                brokers: cluster.bootstrap_servers(),
                flush_frequency,
                flush_bytes: 10 << 20,
                encoding: Encoding::Protobuf,
                ..ProducerConfig::default()
            },
            topic: "events".into(),
            max_export_batch_size: 50_000,
            ..kafka::Config::default()
        },
        &EventFilterConfig::default(),
        ShippingMethod::Sync,
    )
    .unwrap();
    sink.start().await.unwrap();
    let events = |from: usize| {
        (from..from + 48)
            .map(|i| {
                Arc::new(DecoratedEvent {
                    event: Some(Event {
                        id: i.to_string(),
                        ..Event::default()
                    }),
                    ..DecoratedEvent::default()
                })
            })
            .collect()
    };
    sink.handle_new_decorated_events(events(0)).await.unwrap();

    let started = Instant::now();
    let written = sink.handle_new_decorated_events(events(48)).await;
    let elapsed = started.elapsed();
    sink.stop().await.unwrap();

    written.unwrap();
    assert!(
        elapsed < flush_frequency / 5,
        "48 events took {elapsed:?} to deliver"
    );
    assert_eq!(sink.failed_items(), 0);
}
