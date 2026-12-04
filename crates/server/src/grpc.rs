use std::{
    collections::HashMap,
    future::Future,
    pin::Pin,
    sync::{Arc, LazyLock},
    task::{Context, Poll},
    time::Instant,
};

use anyhow::{Result, anyhow};
use axum::extract::State;
use futures::Stream;
use prometheus::{CounterVec, HistogramVec};
use tonic::{Code, Request, Response, Status};
use xatu_proto::xatu::{CreateEventsRequest, CreateEventsResponse, event_ingester_server::EventIngester};

use crate::ingest::{AuthError, Origin, Pipeline};

const MODULE: &str = "event-ingester";

struct Metrics {
    started: CounterVec,
    handled: CounterVec,
    received: CounterVec,
    sent: CounterVec,
    seconds: HistogramVec,
}

static METRICS: LazyLock<Metrics> = LazyLock::new(|| {
    let l = &["grpc_type", "grpc_service", "grpc_method"];
    Metrics {
        started: xatu_common::metrics::counter_vec(
            "grpc_server_started_total",
            "Total number of RPCs started on the server.",
            l,
        ),
        handled: xatu_common::metrics::counter_vec(
            "grpc_server_handled_total",
            "Total number of RPCs completed on the server, regardless of success or failure.",
            &["grpc_type", "grpc_service", "grpc_method", "grpc_code"],
        ),
        received: xatu_common::metrics::counter_vec(
            "grpc_server_msg_received_total",
            "Total number of RPC stream messages received on the server.",
            l,
        ),
        sent: xatu_common::metrics::counter_vec(
            "grpc_server_msg_sent_total",
            "Total number of gRPC stream messages sent by the server.",
            l,
        ),
        seconds: xatu_common::metrics::histogram_vec(
            "grpc_server_handling_seconds",
            "Histogram of response latency (seconds) of gRPC that had been application-level handled by the server.",
            vec![
                0.01, 0.03, 0.1, 0.3, 1.0, 3.0, 6.0, 9.0, 12.0, 15.0, 18.0, 21.0, 24.0, 27.0, 30.0, 33.0,
            ],
            l,
        ),
    }
});

const CODES: [Code; 17] = [
    Code::Ok,
    Code::Cancelled,
    Code::Unknown,
    Code::InvalidArgument,
    Code::DeadlineExceeded,
    Code::NotFound,
    Code::AlreadyExists,
    Code::PermissionDenied,
    Code::ResourceExhausted,
    Code::FailedPrecondition,
    Code::Aborted,
    Code::OutOfRange,
    Code::Unimplemented,
    Code::Internal,
    Code::Unavailable,
    Code::DataLoss,
    Code::Unauthenticated,
];

fn code_name(code: Code) -> &'static str {
    match code {
        Code::Ok => "OK",
        Code::Cancelled => "Canceled",
        Code::Unknown => "Unknown",
        Code::InvalidArgument => "InvalidArgument",
        Code::DeadlineExceeded => "DeadlineExceeded",
        Code::NotFound => "NotFound",
        Code::AlreadyExists => "AlreadyExists",
        Code::PermissionDenied => "PermissionDenied",
        Code::ResourceExhausted => "ResourceExhausted",
        Code::FailedPrecondition => "FailedPrecondition",
        Code::Aborted => "Aborted",
        Code::OutOfRange => "OutOfRange",
        Code::Unimplemented => "Unimplemented",
        Code::Internal => "Internal",
        Code::Unavailable => "Unavailable",
        Code::DataLoss => "DataLoss",
        Code::Unauthenticated => "Unauthenticated",
    }
}

/// gRPC method type label, as `grpc_prometheus` derives it from the stream flags.
pub fn method_type(client_streaming: bool, server_streaming: bool) -> &'static str {
    match (client_streaming, server_streaming) {
        (false, false) => "unary",
        (true, false) => "client_stream",
        (false, true) => "server_stream",
        (true, true) => "bidi_stream",
    }
}

/// Creates every `grpc_server_*` series of a registered method at zero, every
/// code included, as `grpc_prometheus.Register` does.
pub fn register(service: &str, methods: &[(String, &'static str)]) {
    let m = &*METRICS;
    for (method, typ) in methods {
        let labels = [*typ, service, method.as_str()];
        m.started.with_label_values(&labels);
        m.received.with_label_values(&labels);
        m.sent.with_label_values(&labels);
        m.seconds.with_label_values(&labels);
        for code in CODES {
            m.handled
                .with_label_values(&[*typ, service, method.as_str(), code_name(code)]);
        }
    }
}

/// Methods of a service in the xatu descriptor set with their `grpc_type` label.
pub fn descriptor_methods(service: &str) -> Result<Vec<(String, &'static str)>> {
    let pool = crate::redact::pool()?;
    let svc = pool
        .get_service_by_name(service)
        .ok_or_else(|| anyhow!("service {service} not found in descriptor set"))?;
    Ok(svc
        .methods()
        .map(|m| {
            (
                m.name().to_string(),
                method_type(m.is_client_streaming(), m.is_server_streaming()),
            )
        })
        .collect())
}

/// Records a unary RPC the client gave up on (deadline or cancellation) before it finished, counted and
/// logged as an `Internal` error with `context canceled`.
struct Abandoned<'a> {
    service: &'a str,
    method: &'a str,
    start: Instant,
    finished: bool,
}

impl Drop for Abandoned<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let elapsed = self.start.elapsed();
        tracing::error!(
            component = "server",
            method = %format!("/{}/{}", self.service, self.method),
            duration = elapsed.as_nanos() as u64,
            error = "rpc error: code = Internal desc = context canceled",
            "RPC Error"
        );
        let m = &*METRICS;
        m.handled
            .with_label_values(&["unary", self.service, self.method, code_name(Code::Internal)])
            .inc();
        m.seconds
            .with_label_values(&["unary", self.service, self.method])
            .observe(elapsed.as_secs_f64());
    }
}

/// Records grpc-prometheus style metrics for a unary RPC and logs failures.
pub async fn observe<T, F>(service: &str, method: &str, fut: F) -> Result<Response<T>, Status>
where
    F: Future<Output = Result<Response<T>, Status>>,
{
    let m = &*METRICS;
    let labels = ["unary", service, method];
    m.started.with_label_values(&labels).inc();
    m.received.with_label_values(&labels).inc();
    let start = Instant::now();
    let mut abandoned = Abandoned {
        service,
        method,
        start,
        finished: false,
    };
    let res = fut.await;
    abandoned.finished = true;
    let elapsed = start.elapsed();
    let code = match &res {
        Ok(_) => {
            m.sent.with_label_values(&labels).inc();
            Code::Ok
        }
        Err(s) => {
            tracing::error!(
                component = "server",
                method = %format!("/{service}/{method}"),
                duration = elapsed.as_nanos() as u64,
                error = %format!("rpc error: code = {} desc = {}", code_name(s.code()), s.message()),
                "RPC Error"
            );
            s.code()
        }
    };
    m.handled
        .with_label_values(&["unary", service, method, code_name(code)])
        .inc();
    m.seconds
        .with_label_values(&labels)
        .observe(elapsed.as_secs_f64());
    res
}

/// A server-streaming response that records grpc-prometheus style metrics: one
/// sent message per item and the handled code when the stream ends, or
/// `Canceled` when the client goes away first.
pub struct ObservedStream<T> {
    inner: Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>,
    service: &'static str,
    method: &'static str,
    start: Instant,
    done: bool,
}

impl<T> ObservedStream<T> {
    pub fn new(
        service: &'static str,
        method: &'static str,
        inner: Pin<Box<dyn Stream<Item = Result<T, Status>> + Send>>,
    ) -> Self {
        let m = &*METRICS;
        let labels = ["server_stream", service, method];
        m.started.with_label_values(&labels).inc();
        m.received.with_label_values(&labels).inc();
        Self {
            inner,
            service,
            method,
            start: Instant::now(),
            done: false,
        }
    }

    fn finish(&mut self, code: Code) {
        if self.done {
            return;
        }
        self.done = true;
        let m = &*METRICS;
        m.handled
            .with_label_values(&["server_stream", self.service, self.method, code_name(code)])
            .inc();
        m.seconds
            .with_label_values(&["server_stream", self.service, self.method])
            .observe(self.start.elapsed().as_secs_f64());
    }
}

impl<T> Stream for ObservedStream<T> {
    type Item = Result<T, Status>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let res = self.inner.as_mut().poll_next(cx);
        match &res {
            Poll::Ready(Some(Ok(_))) => METRICS
                .sent
                .with_label_values(&["server_stream", self.service, self.method])
                .inc(),
            Poll::Ready(Some(Err(s))) => {
                let code = s.code();
                self.finish(code);
            }
            Poll::Ready(None) => self.finish(Code::Ok),
            Poll::Pending => {}
        }
        res
    }
}

impl<T> Drop for ObservedStream<T> {
    fn drop(&mut self) {
        self.finish(Code::Cancelled);
    }
}

/// Answers calls to services that are not registered with `Unimplemented` and
/// `unknown service <name>`.
pub async fn unknown_service(
    uri: tonic::codegen::http::Uri,
) -> tonic::codegen::http::Response<axum::body::Body> {
    let service = uri
        .path()
        .trim_start_matches('/')
        .split('/')
        .next()
        .unwrap_or_default()
        .to_string();
    Status::unimplemented(format!("unknown service {service}")).into_http()
}

/// Method names of every registered service, keyed by full service name.
pub type KnownMethods = HashMap<String, Vec<(String, &'static str)>>;

/// Answers calls to unregistered methods of registered services with
/// `Unimplemented` and a message naming the method; tonic's generated servers
/// reply without a message.
pub async fn unknown_method(
    State(known): State<Arc<KnownMethods>>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let path = req.uri().path().trim_start_matches('/');
    if let Some((service, method)) = path.rsplit_once('/')
        && let Some(methods) = known.get(service)
        && !methods.iter().any(|(m, _)| m == method)
    {
        return Status::unimplemented(format!("unknown method {method} for service {service}")).into_http();
    }
    next.run(req).await
}

pub fn origin<T>(req: &Request<T>) -> Origin {
    let md = req.metadata();
    let get = |k: &str| md.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
    Origin {
        real_ip: get("x-real-ip"),
        forwarded_for: get("x-forwarded-for"),
        peer: req.remote_addr().map(|a| a.ip()),
    }
}

pub struct EventIngesterService {
    pub pipeline: Arc<Pipeline>,
}

#[tonic::async_trait]
impl EventIngester for EventIngesterService {
    async fn create_events(
        &self,
        request: Request<CreateEventsRequest>,
    ) -> Result<Response<CreateEventsResponse>, Status> {
        observe("xatu.EventIngester", "CreateEvents", async {
            let origin = origin(&request);
            let header = request
                .metadata()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let identity = self
                .pipeline
                .authenticate(header.as_deref())
                .map_err(|e| match e {
                    AuthError::Missing | AuthError::Failed(_) => Status::unauthenticated(e.to_string()),
                })?;
            let events = request.into_inner().events;
            tracing::debug!(
                "server/module" = MODULE,
                events = events.len(),
                "Received batch of events"
            );
            let count = self
                .pipeline
                .process_and_send(MODULE, events, identity.as_ref(), &origin)
                .await
                .map_err(|e| Status::internal(e.to_string()))?;
            Ok(Response::new(CreateEventsResponse {
                events_ingested: Some(pbjson_types::UInt64Value { value: count }),
            }))
        })
        .await
    }
}
