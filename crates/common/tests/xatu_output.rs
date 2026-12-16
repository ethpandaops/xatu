use std::{
    sync::{
        Arc, Mutex,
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
    output::{Queued, Sink, xatu},
    processor::ShippingMethod,
};
use xatu_proto::xatu::{
    ClientMeta, CreateEventsRequest, CreateEventsResponse, DecoratedEvent, Epoch, Event, Meta, ServerMeta,
    client_meta::{AdditionalData, AdditionalEthV1EventsHeadData},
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

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<DecoratedEvent>>>);

#[tonic::async_trait]
impl EventIngester for Recorder {
    async fn create_events(
        &self,
        request: Request<CreateEventsRequest>,
    ) -> Result<Response<CreateEventsResponse>, Status> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(request.into_inner().events);
        Ok(Response::new(CreateEventsResponse::default()))
    }
}

fn client(name: &str) -> ClientMeta {
    ClientMeta {
        name: name.into(),
        labels: (0..8).map(|i| (format!("label-{i}"), i.to_string())).collect(),
        ..Default::default()
    }
}

fn head(epoch: u64) -> AdditionalData {
    AdditionalData::EthV1EventsHead(AdditionalEthV1EventsHeadData {
        epoch: Some(Epoch {
            number: epoch,
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn event(id: &str, meta: Option<Meta>) -> Arc<DecoratedEvent> {
    Arc::new(DecoratedEvent {
        event: Some(Event {
            name: 1,
            id: id.into(),
            ..Default::default()
        }),
        meta,
        data: None,
    })
}

#[tokio::test]
async fn events_sharing_client_meta_arrive_with_their_full_meta() {
    let incoming = TcpIncoming::bind(([127, 0, 0, 1], 0).into()).unwrap();
    let addr = incoming.local_addr().unwrap();
    let recorder = Recorder::default();
    tokio::spawn(
        Server::builder()
            .add_service(
                EventIngesterServer::new(recorder.clone()).accept_compressed(CompressionEncoding::Gzip),
            )
            .serve_with_incoming(incoming),
    );
    let sink = xatu::new(
        "shared-meta",
        xatu::Config {
            address: addr.to_string(),
            ..Default::default()
        },
        &EventFilterConfig::default(),
        ShippingMethod::Async,
    )
    .unwrap();
    sink.start().await.unwrap();

    let shared = Arc::new(client("shared"));
    let own_additional_data = Some(Meta {
        client: Some(ClientMeta {
            additional_data: Some(head(2)),
            ..Default::default()
        }),
        server: None,
    });
    let full = Some(Meta {
        client: Some(ClientMeta {
            additional_data: Some(head(3)),
            ..client("full")
        }),
        server: Some(ServerMeta::default()),
    });
    let queued = [
        Queued {
            event: event("a", None),
            client: Some(shared.clone()),
        },
        Queued {
            event: event("b", own_additional_data),
            client: Some(shared.clone()),
        },
        Queued {
            event: event("c", full),
            client: None,
        },
        Queued {
            event: event("", None),
            client: Some(shared),
        },
    ];
    let expected: Vec<DecoratedEvent> = queued.iter().map(|q| (*q.materialize()).clone()).collect();
    for q in queued {
        match q.client {
            Some(c) => sink.admit_shared_meta_event(q.event, c).await.1.unwrap(),
            None => sink.handle_new_decorated_event(q.event).await.unwrap(),
        }
    }
    sink.stop().await.unwrap();

    assert_eq!(*recorder.0.lock().unwrap(), expected);
    assert_eq!(
        expected[1].meta.as_ref().unwrap().client.as_ref().unwrap().name,
        "shared"
    );
    assert_eq!(
        expected[1]
            .meta
            .as_ref()
            .unwrap()
            .client
            .as_ref()
            .unwrap()
            .additional_data,
        Some(head(2))
    );
    assert_eq!(expected[3].event.as_ref().unwrap().id, "");
}
