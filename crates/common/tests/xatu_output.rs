use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use tonic::{
    Request, Response, Status,
    codec::CompressionEncoding,
    transport::{Server, server::TcpIncoming},
};
use xatu_common::{
    filter::EventFilterConfig,
    metrics,
    output::{Sink, xatu},
    processor::ShippingMethod,
};
use xatu_proto::xatu::{
    CreateEventsRequest, CreateEventsResponse, DecoratedEvent,
    event_ingester_server::{EventIngester, EventIngesterServer},
};

struct Unavailable(Arc<AtomicUsize>);

#[tonic::async_trait]
impl EventIngester for Unavailable {
    async fn create_events(
        &self,
        _: Request<CreateEventsRequest>,
    ) -> Result<Response<CreateEventsResponse>, Status> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Err(Status::unavailable("ingester overloaded"))
    }
}

#[tokio::test]
async fn a_batch_dropped_after_its_retries_counts_as_failed_once() {
    let incoming = TcpIncoming::bind(([127, 0, 0, 1], 0).into()).unwrap();
    let addr = incoming.local_addr().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let ingester =
        EventIngesterServer::new(Unavailable(calls.clone())).accept_compressed(CompressionEncoding::Gzip);
    tokio::spawn(
        Server::builder()
            .add_service(ingester)
            .serve_with_incoming(incoming),
    );
    let config = xatu::Config {
        address: addr.to_string(),
        retry: xatu::RetryConfig {
            scalar: Duration::from_millis(1),
            ..Default::default()
        },
        ..Default::default()
    };
    let sink = xatu::new(
        "exhausted-retries",
        config,
        &EventFilterConfig::default(),
        ShippingMethod::Sync,
    )
    .unwrap();
    sink.start().await.unwrap();

    let events = (0..5).map(|_| Arc::new(DecoratedEvent::default())).collect();
    assert!(sink.handle_new_decorated_events(events).await.is_err());
    sink.stop().await.unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert_eq!(sink.failed_items(), 5);
    let failed: Vec<String> = metrics::gather_text()
        .lines()
        .filter(|l| l.starts_with("xatu_processor_items_failed_total") && l.contains("exhausted-retries"))
        .map(str::to_string)
        .collect();
    assert_eq!(
        failed,
        ["xatu_processor_items_failed_total{processor=\"xatu_output_xatu_exhausted-retries\"} 5"]
    );
}

struct Accepting;

#[tonic::async_trait]
impl EventIngester for Accepting {
    async fn create_events(
        &self,
        _: Request<CreateEventsRequest>,
    ) -> Result<Response<CreateEventsResponse>, Status> {
        Ok(Response::new(CreateEventsResponse::default()))
    }
}

#[tokio::test]
async fn a_successful_call_counts_its_response_as_received() {
    let incoming = TcpIncoming::bind(([127, 0, 0, 1], 0).into()).unwrap();
    let addr = incoming.local_addr().unwrap();
    tokio::spawn(
        Server::builder()
            .add_service(EventIngesterServer::new(Accepting).accept_compressed(CompressionEncoding::Gzip))
            .serve_with_incoming(incoming),
    );
    let config = xatu::Config {
        address: addr.to_string(),
        ..Default::default()
    };
    let sink = xatu::new(
        "accepted",
        config,
        &EventFilterConfig::default(),
        ShippingMethod::Sync,
    )
    .unwrap();
    sink.start().await.unwrap();
    sink.handle_new_decorated_events(vec![Arc::new(DecoratedEvent::default())])
        .await
        .unwrap();
    sink.stop().await.unwrap();

    let received: Vec<String> = metrics::gather_text()
        .lines()
        .filter(|l| l.starts_with("grpc_client_msg_received_total"))
        .map(str::to_string)
        .collect();
    assert_eq!(
        received,
        [
            "grpc_client_msg_received_total{grpc_method=\"CreateEvents\",grpc_service=\"xatu.EventIngester\",grpc_type=\"unary\"} 1"
        ]
    );
}

struct StallsFirstCall(Arc<AtomicUsize>);

#[tonic::async_trait]
impl EventIngester for StallsFirstCall {
    async fn create_events(
        &self,
        _: Request<CreateEventsRequest>,
    ) -> Result<Response<CreateEventsResponse>, Status> {
        if self.0.fetch_add(1, Ordering::SeqCst) == 0 {
            std::future::pending::<()>().await;
        }
        Ok(Response::new(CreateEventsResponse::default()))
    }
}

#[tokio::test]
async fn a_stalled_attempt_is_retried_within_the_export_timeout() {
    let incoming = TcpIncoming::bind(([127, 0, 0, 1], 0).into()).unwrap();
    let addr = incoming.local_addr().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    tokio::spawn(
        Server::builder()
            .add_service(
                EventIngesterServer::new(StallsFirstCall(calls.clone()))
                    .accept_compressed(CompressionEncoding::Gzip),
            )
            .serve_with_incoming(incoming),
    );
    let config = xatu::Config {
        address: addr.to_string(),
        export_timeout: Duration::from_secs(5),
        retry: xatu::RetryConfig {
            scalar: Duration::ZERO,
            attempt_timeout: Duration::from_millis(500),
            ..Default::default()
        },
        ..Default::default()
    };
    let sink = xatu::new(
        "stalled-attempt",
        config,
        &EventFilterConfig::default(),
        ShippingMethod::Sync,
    )
    .unwrap();
    sink.start().await.unwrap();

    sink.handle_new_decorated_events(vec![Arc::new(DecoratedEvent::default())])
        .await
        .unwrap();
    sink.stop().await.unwrap();

    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn retry_backoff_beyond_the_largest_duration_keeps_retrying() {
    let incoming = TcpIncoming::bind(([127, 0, 0, 1], 0).into()).unwrap();
    let addr = incoming.local_addr().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    tokio::spawn(
        Server::builder()
            .add_service(
                EventIngesterServer::new(Unavailable(calls.clone()))
                    .accept_compressed(CompressionEncoding::Gzip),
            )
            .serve_with_incoming(incoming),
    );
    let config = xatu::Config {
        address: addr.to_string(),
        export_timeout: Duration::ZERO,
        batch_timeout: Duration::from_secs(10_000_000_000),
        retry: xatu::RetryConfig {
            enabled: true,
            scalar: Duration::from_secs(5_000_000_000_000_000_000),
            max_attempts: 4,
            ..Default::default()
        },
        keep_alive: xatu::KeepAliveConfig {
            enabled: Some(false),
            ..Default::default()
        },
        ..Default::default()
    };
    let sink = xatu::new(
        "huge-backoff",
        config,
        &EventFilterConfig::default(),
        ShippingMethod::Sync,
    )
    .unwrap();
    sink.start().await.unwrap();

    let err = sink
        .handle_new_decorated_events(vec![Arc::new(DecoratedEvent::default())])
        .await
        .unwrap_err();
    assert!(err.to_string().contains("ingester overloaded"), "{err}");
    assert_eq!(calls.load(Ordering::SeqCst), 4);
}
