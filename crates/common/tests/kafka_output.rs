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
async fn every_worker_batch_stays_queued_through_a_long_linger() {
    let cluster = MockCluster::new(1).unwrap();
    cluster.create_topic("events", 64, 1).unwrap();
    let linger = Duration::from_secs(10);
    let (workers, batch) = (2, 100_000);
    let sink = kafka::new(
        "linger-burst",
        kafka::Config {
            producer: ProducerConfig {
                brokers: cluster.bootstrap_servers(),
                flush_frequency: linger,
                encoding: Encoding::Protobuf,
                ..ProducerConfig::default()
            },
            topic: "events".into(),
            max_queue_size: workers * batch,
            max_export_batch_size: batch,
            workers,
            ..kafka::Config::default()
        },
        &EventFilterConfig::default(),
        ShippingMethod::Sync,
    )
    .unwrap();
    sink.start().await.unwrap();

    let events = (0..workers * batch)
        .map(|i| {
            Arc::new(DecoratedEvent {
                event: Some(Event {
                    id: i.to_string(),
                    ..Event::default()
                }),
                ..DecoratedEvent::default()
            })
        })
        .collect();
    let started = Instant::now();
    let written = sink.handle_new_decorated_events(events).await;
    let elapsed = started.elapsed();
    sink.stop().await.unwrap();

    written.unwrap();
    assert!(
        elapsed < linger * 2,
        "both batches lingered together, took {elapsed:?}"
    );
    assert_eq!(sink.failed_items(), 0);
}
