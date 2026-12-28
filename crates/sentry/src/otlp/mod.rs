//! Receives client telemetry events as OTLP logs and turns each event into its
//! own typed Xatu event through converters registered by event name and schema
//! version. It also receives OTLP metrics and turns each data point of an
//! allowlisted metric into a Xatu event.

mod cl;
mod datapoints;
mod decode;
mod http;
mod isprint;
mod orbit;
mod pq;
mod record;

use std::{collections::HashMap, net::SocketAddr, sync::Arc, time::Duration};

use anyhow::{Result, anyhow, bail};
use futures::future::BoxFuture;
use opentelemetry_proto::tonic::{
    collector::{
        logs::v1::{
            ExportLogsPartialSuccess, ExportLogsServiceRequest, ExportLogsServiceResponse,
            logs_service_server::{LogsService, LogsServiceServer},
        },
        metrics::v1::{
            ExportMetricsPartialSuccess, ExportMetricsServiceRequest, ExportMetricsServiceResponse,
            metrics_service_server::{MetricsService, MetricsServiceServer},
        },
    },
    logs::v1::LogRecord,
    metrics::v1::Metric,
    resource::v1::Resource,
};
use prometheus::CounterVec;
use prost::Message;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;
use tonic::codec::CompressionEncoding;
use tracing::Instrument;
use xatu_proto::{
    Timestamp,
    xatu::{ClientMeta, DecoratedEvent, Event, telemetry::metrics},
};

use record::{new_record, schema_version};

/// The OTLP/HTTP logs path.
pub const LOGS_PATH: &str = "/v1/logs";
/// The OTLP/HTTP metrics path.
pub const METRICS_PATH: &str = "/v1/metrics";

const MAX_REQUEST_BYTES: usize = 16 << 20;
const MAX_HELD_BYTES: usize = 32 << 20;
const METADATA_POLL: Duration = Duration::from_millis(250);

/// `otlp`: the OTLP receiver for client telemetry events and metrics.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Turns the receiver on.
    pub enabled: bool,
    /// Listen address of the OTLP `LogsService` and `MetricsService` over gRPC;
    /// empty disables it.
    pub grpc_addr: String,
    /// Listen address of OTLP/HTTP protobuf logs at `/v1/logs` and metrics at
    /// `/v1/metrics`; empty disables it.
    pub http_addr: String,
    /// Allowlists metrics by name prefix. Each data point of an allowlisted
    /// metric becomes a Xatu event; data points of other metrics are accepted
    /// and discarded.
    pub metric_name_prefixes: Vec<String>,
    /// Leaves the event ID of OTLP events empty instead of generating one.
    /// Only for outputs whose receivers accept events without an ID.
    pub omit_event_ids: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            grpc_addr: ":4317".into(),
            http_addr: ":4318".into(),
            metric_name_prefixes: Vec::new(),
            omit_event_ids: false,
        }
    }
}

impl Config {
    /// Checks an enabled receiver has an address to listen on.
    pub fn validate(&self) -> Result<()> {
        if self.enabled && self.grpc_addr.is_empty() && self.http_addr.is_empty() {
            bail!("otlp: grpcAddr or httpAddr is required when enabled");
        }
        Ok(())
    }
}

/// The result of handing a converted event to the outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// An output may have acted without reporting admission.
    Unknown,
    /// All applicable outputs admitted the event.
    Admitted,
    /// All outputs intentionally ignored the event.
    Filtered,
    /// The event failed before any output could act.
    Rejected,
    /// Like `Rejected`, with a transient failure.
    Unavailable,
    /// An output rejected the event and another may have acted.
    Incomplete,
}

/// Returns the client metadata of new events, or why it is not available yet.
pub type MetaFn = Arc<dyn Fn() -> Result<ClientMeta> + Send + Sync>;

/// Hands a converted event to the outputs with the client meta it shares with
/// the other events of its request, and reports its admission. The event has
/// no client meta of its own. The token is cancelled once the request that
/// carried the event is cancelled.
pub type EmitFn = Arc<
    dyn Fn(DecoratedEvent, Arc<ClientMeta>, CancellationToken) -> BoxFuture<'static, Admission> + Send + Sync,
>;

/// Turns telemetry events of one event name and schema version into typed
/// Xatu events.
#[derive(Clone, Copy)]
struct Converter {
    event_name: &'static str,
    schema_version: &'static str,
    /// Sets the event name and data from the record. An error rejects the record.
    convert: fn(&record::Record<'_>, &mut DecoratedEvent) -> Result<(), String>,
}

const RESULT_ADMITTED: &str = "admitted";
const RESULT_ADMISSION_REJECTED: &str = "admission_rejected";
const RESULT_ADMISSION_INCOMPLETE: &str = "admission_incomplete";
const RESULT_ADMISSION_UNKNOWN: &str = "admission_unknown";
const RESULT_FILTERED: &str = "filtered";
const RESULT_UNSUPPORTED: &str = "unsupported";
const RESULT_REJECTED: &str = "rejected";
const RESULT_UNAVAILABLE: &str = "unavailable";
const RESULT_CANCELLED: &str = "cancelled";
const RESULT_NOT_ALLOWED: &str = "not_allowed";

struct Metrics {
    records: CounterVec,
    points: CounterVec,
}

impl Metrics {
    fn new() -> Self {
        Self {
            records: xatu_common::metrics::counter_vec(
                "xatu_sentry_otlp_log_records_total",
                "Decoded OTLP log record attempts by event name and Sentry admission result. \
                 Admitted means handed off to all applicable output queues, before export or storage.",
                &["event_name", "result"],
            ),
            points: xatu_common::metrics::counter_vec(
                "xatu_sentry_otlp_metric_data_points_total",
                "OTLP metric data point attempts by allowlisted metric name and Sentry admission result. \
                 Data points of metrics outside the allowlist count as not_allowed with an empty metric name.",
                &["metric_name", "result"],
            ),
        }
    }
}

/// Serves the OTLP `LogsService` and `MetricsService` over gRPC and their
/// OTLP/HTTP protobuf equivalents.
///
/// A record whose event name and schema version have no converter is accepted
/// and discarded. Conversion and output rejections are reported through partial
/// success. Transient failures fail the whole request as unavailable if no
/// output can have acted on it.
pub struct Receiver {
    inner: Arc<Inner>,
    stop: CancellationToken,
    servers: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

struct Inner {
    stop: CancellationToken,
    /// The bytes of requests that may wait for the client metadata.
    held: Arc<Semaphore>,
    config: Config,
    meta: MetaFn,
    emit: EmitFn,
    metrics: Metrics,
    converters: HashMap<(&'static str, &'static str), Converter>,
}

enum Source<'a> {
    Log {
        resource: Option<&'a Resource>,
        record: &'a LogRecord,
        converter: Converter,
    },
    Point {
        resource: Arc<metrics::Metric>,
        scope: &'a str,
        metric: &'a Metric,
        index: usize,
    },
}

struct Pending<'a> {
    label: &'a str,
    source: Source<'a>,
}

#[derive(Default)]
struct Outcome {
    rejected: i64,
    first_rejection: String,
    retryable: bool,
    may_have_side_effects: bool,
}

impl Outcome {
    fn reject(&mut self, count: usize, message: impl Into<String>) {
        if self.rejected == 0 {
            self.first_rejection = message.into();
        }
        self.rejected += count as i64;
    }
}

fn new_event(time_ns: i64) -> DecoratedEvent {
    DecoratedEvent {
        event: Some(Event {
            name: 0,
            date_time: Some(Timestamp {
                seconds: time_ns.div_euclid(1_000_000_000),
                nanos: time_ns.rem_euclid(1_000_000_000) as i32,
            }),
            id: String::new(),
        }),
        meta: None,
        data: None,
    }
}

impl Receiver {
    /// A receiver for every registered converter, counting into the
    /// `xatu_sentry_otlp_*` metrics.
    pub fn new(config: Config, meta: MetaFn, emit: EmitFn) -> Result<Self> {
        let stop = CancellationToken::new();
        let mut converters = HashMap::new();
        for c in pq::converters()
            .into_iter()
            .chain(cl::converters())
            .chain(orbit::converters())
        {
            if converters.insert((c.event_name, c.schema_version), c).is_some() {
                bail!("duplicate converter for {} {}", c.event_name, c.schema_version);
            }
        }
        Ok(Self {
            inner: Arc::new(Inner {
                stop: stop.clone(),
                held: Arc::new(Semaphore::new(MAX_HELD_BYTES)),
                config,
                meta,
                emit,
                metrics: Metrics::new(),
                converters,
            }),
            stop,
            servers: std::sync::Mutex::new(Vec::new()),
        })
    }

    /// Listens on the configured addresses and serves in the background,
    /// returning the bound gRPC and HTTP addresses.
    pub async fn start(&self) -> Result<(Option<SocketAddr>, Option<SocketAddr>)> {
        let mut grpc = None;
        let mut http = None;
        let mut servers = Vec::new();
        if !self.inner.config.grpc_addr.is_empty() {
            let listener = bind(&self.inner.config.grpc_addr)
                .await
                .map_err(|e| anyhow!("listen on OTLP gRPC address: {e}"))?;
            let addr = listener.local_addr()?;
            let incoming = tonic::transport::server::TcpIncoming::from(listener).with_nodelay(Some(true));
            let router = tonic::transport::Server::builder()
                .add_service(
                    LogsServiceServer::new(Grpc(self.inner.clone()))
                        .accept_compressed(CompressionEncoding::Gzip)
                        .send_compressed(CompressionEncoding::Gzip)
                        .max_decoding_message_size(MAX_REQUEST_BYTES),
                )
                .add_service(
                    MetricsServiceServer::new(Grpc(self.inner.clone()))
                        .accept_compressed(CompressionEncoding::Gzip)
                        .send_compressed(CompressionEncoding::Gzip)
                        .max_decoding_message_size(MAX_REQUEST_BYTES),
                );
            let stop = self.stop.clone();
            servers.push(tokio::spawn(
                async move {
                    if let Err(e) = router
                        .serve_with_incoming_shutdown(incoming, stop.cancelled_owned())
                        .await
                    {
                        tracing::error!(module = "sentry/otlp", error = %e, "OTLP gRPC server stopped");
                    }
                }
                .in_current_span(),
            ));
            tracing::info!(module = "sentry/otlp", address = %addr, "Receiving OTLP logs and metrics over gRPC");
            grpc = Some(addr);
        }
        if !self.inner.config.http_addr.is_empty() {
            let listener = bind(&self.inner.config.http_addr)
                .await
                .map_err(|e| anyhow!("listen on OTLP HTTP address: {e}"))?;
            let addr = listener.local_addr()?;
            let router = http::router(self.inner.clone());
            let listener = axum::serve::ListenerExt::tap_io(listener, |tcp| {
                let _ = tcp.set_nodelay(true);
            });
            let stop = self.stop.clone();
            servers.push(tokio::spawn(
                async move {
                    if let Err(e) = axum::serve(listener, router)
                        .with_graceful_shutdown(stop.cancelled_owned())
                        .await
                    {
                        tracing::error!(module = "sentry/otlp", error = %e, "OTLP HTTP server stopped");
                    }
                }
                .in_current_span(),
            ));
            tracing::info!(module = "sentry/otlp", address = %addr, "Receiving OTLP logs and metrics over HTTP");
            http = Some(addr);
        }
        self.servers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend(servers);
        Ok((grpc, http))
    }

    /// Stops both servers, letting in-flight requests finish.
    pub async fn stop(&self) {
        self.stop.cancel();
        let servers = std::mem::take(
            &mut *self
                .servers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for server in servers {
            let _ = server.await;
        }
    }
}

/// Binds like Go's `net.Listen("tcp", addr)`: a bare `:port` listens on every
/// IPv6 and IPv4 address, or on every IPv4 address where IPv6 is unavailable.
async fn bind(addr: &str) -> Result<tokio::net::TcpListener> {
    let result = match addr.strip_prefix(':') {
        Some(port) => match tokio::net::TcpListener::bind(format!("[::]:{port}")).await {
            Err(e)
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
                ) =>
            {
                tokio::net::TcpListener::bind(format!("0.0.0.0:{port}")).await
            }
            result => result,
        },
        None => tokio::net::TcpListener::bind(addr).await,
    };
    result.map_err(|e| anyhow!("listen tcp {addr}: bind: {}", os_error_text(&e)))
}

fn os_error_text(e: &std::io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

/// Runs `export` in its own task, like a Go handler whose context is cancelled
/// when the client goes away: dropping the returned future cancels the token
/// the export sees, and the export keeps running to account for every record.
async fn detached<T: Send + 'static>(
    export: impl FnOnce(CancellationToken) -> BoxFuture<'static, Result<T, String>>,
) -> Result<T, String> {
    let token = CancellationToken::new();
    let _cancel_on_drop = token.clone().drop_guard();
    tokio::spawn(export(token).in_current_span())
        .await
        .map_err(|e| e.to_string())?
}

impl Inner {
    fn metric_allowed(&self, name: &str) -> bool {
        self.config
            .metric_name_prefixes
            .iter()
            .any(|p| name.starts_with(p.as_str()))
    }

    async fn receive_logs(
        self: &Arc<Self>,
        req: ExportLogsServiceRequest,
        cancel: &CancellationToken,
    ) -> Result<ExportLogsServiceResponse, String> {
        let req = Arc::new(req);
        let (inner, held) = (Arc::clone(self), Arc::clone(&req));
        if self.hold(req.encoded_len(), async move {
            inner
                .export_logs(&held, &CancellationToken::new())
                .await
                .map(|_| ())
        }) {
            return Ok(ExportLogsServiceResponse::default());
        }
        self.export_logs(&req, cancel).await
    }

    async fn receive_metrics(
        self: &Arc<Self>,
        req: ExportMetricsServiceRequest,
        cancel: &CancellationToken,
    ) -> Result<ExportMetricsServiceResponse, String> {
        let req = Arc::new(req);
        let (inner, held) = (Arc::clone(self), Arc::clone(&req));
        if self.hold(req.encoded_len(), async move {
            inner
                .export_metrics(&held, &CancellationToken::new())
                .await
                .map(|_| ())
        }) {
            return Ok(ExportMetricsServiceResponse::default());
        }
        self.export_metrics(&req, cancel).await
    }

    /// Runs `export` once the client metadata is available. Clients send records once, at start,
    /// that they never repeat, while the beacon node cannot describe itself yet, and may drop a
    /// refused request. Returns false when the metadata is available or too much is already held.
    fn hold(
        self: &Arc<Self>,
        bytes: usize,
        export: impl Future<Output = Result<(), String>> + Send + 'static,
    ) -> bool {
        if (self.meta)().is_ok() {
            return false;
        }
        let Ok(permit) = u32::try_from(bytes)
            .map_err(|_| ())
            .and_then(|n| Arc::clone(&self.held).try_acquire_many_owned(n).map_err(|_| ()))
        else {
            return false;
        };
        let inner = Arc::clone(self);
        tokio::spawn(
            async move {
                let _permit = permit;
                while (inner.meta)().is_err() {
                    tokio::select! {
                        () = inner.stop.cancelled() => return,
                        () = tokio::time::sleep(METADATA_POLL) => {}
                    }
                }
                if let Err(e) = export.await {
                    tracing::warn!(module = "sentry/otlp", error = %e, "Dropped OTLP telemetry held at start");
                }
            }
            .in_current_span(),
        );
        true
    }

    async fn export_logs(
        &self,
        req: &ExportLogsServiceRequest,
        cancel: &CancellationToken,
    ) -> Result<ExportLogsServiceResponse, String> {
        let mut pending = Vec::new();
        let mut unsupported = 0usize;
        for resource_logs in &req.resource_logs {
            for scope_logs in &resource_logs.scope_logs {
                for record in &scope_logs.log_records {
                    let version = schema_version(record);
                    let Some(&converter) = self.converters.get(&(record.event_name.as_str(), version)) else {
                        unsupported += 1;
                        tracing::debug!(
                            module = "sentry/otlp",
                            event_name = %record.event_name,
                            schema_version = %version,
                            "Discarded OTLP record without a converter"
                        );
                        continue;
                    };
                    pending.push(Pending {
                        label: converter.event_name,
                        source: Source::Log {
                            resource: resource_logs.resource.as_ref(),
                            record,
                            converter,
                        },
                    });
                }
            }
        }
        if unsupported > 0 {
            self.metrics
                .records
                .with_label_values(&[RESULT_UNSUPPORTED, RESULT_UNSUPPORTED])
                .inc_by(unsupported as f64);
        }
        let (rejected, message) = self.admit(pending, &self.metrics.records, cancel).await?;
        Ok(ExportLogsServiceResponse {
            partial_success: (rejected > 0).then_some(ExportLogsPartialSuccess {
                rejected_log_records: rejected,
                error_message: message,
            }),
        })
    }

    async fn export_metrics(
        &self,
        req: &ExportMetricsServiceRequest,
        cancel: &CancellationToken,
    ) -> Result<ExportMetricsServiceResponse, String> {
        let mut pending = Vec::new();
        let mut not_allowed = 0usize;
        for resource_metrics in &req.resource_metrics {
            let resource = Arc::new(datapoints::resource_identity(resource_metrics.resource.as_ref()));
            for scope_metrics in &resource_metrics.scope_metrics {
                let scope = scope_metrics.scope.as_ref().map_or("", |s| s.name.as_str());
                for metric in &scope_metrics.metrics {
                    let points = datapoints::data_point_count(metric);
                    if !self.metric_allowed(&metric.name) {
                        not_allowed += points;
                        continue;
                    }
                    for index in 0..points {
                        pending.push(Pending {
                            label: &metric.name,
                            source: Source::Point {
                                resource: resource.clone(),
                                scope,
                                metric,
                                index,
                            },
                        });
                    }
                }
            }
        }
        if not_allowed > 0 {
            self.metrics
                .points
                .with_label_values(&["", RESULT_NOT_ALLOWED])
                .inc_by(not_allowed as f64);
        }
        let (rejected, message) = self.admit(pending, &self.metrics.points, cancel).await?;
        Ok(ExportMetricsServiceResponse {
            partial_success: (rejected > 0).then_some(ExportMetricsPartialSuccess {
                rejected_data_points: rejected,
                error_message: message,
            }),
        })
    }

    async fn admit(
        &self,
        pending: Vec<Pending<'_>>,
        counter: &CounterVec,
        cancel: &CancellationToken,
    ) -> Result<(i64, String), String> {
        let count = |label: &str, result: &str| counter.with_label_values(&[label, result]).inc();
        if pending.is_empty() {
            return Ok((0, String::new()));
        }
        let meta = match (self.meta)() {
            Ok(meta) => Arc::new(meta),
            Err(e) => {
                for p in &pending {
                    count(p.label, RESULT_UNAVAILABLE);
                }
                return Err(format!("client metadata is not available yet: {e}"));
            }
        };

        let mut outcome = Outcome::default();
        for (i, p) in pending.iter().enumerate() {
            if cancel.is_cancelled() {
                for remaining in &pending[i..] {
                    count(remaining.label, RESULT_CANCELLED);
                }
                outcome.reject(pending.len() - i, "request canceled before admission");
                outcome.retryable = true;
                break;
            }
            match convert(&p.source) {
                Err(e) => {
                    count(p.label, RESULT_REJECTED);
                    let e: String = e.chars().take(256).collect();
                    outcome.reject(1, format!("{}: {e}", p.label));
                }
                Ok(mut event) => {
                    if !self.config.omit_event_ids
                        && let Some(e) = event.event.as_mut()
                    {
                        e.id = uuid::Uuid::new_v4().to_string();
                    }
                    let admission = (self.emit)(event, meta.clone(), cancel.clone()).await;
                    record_admission(p.label, admission, &mut outcome, &count);
                }
            }
        }

        if outcome.retryable && !outcome.may_have_side_effects {
            return Err("output admission is temporarily unavailable".into());
        }
        if outcome.rejected > 0 {
            tracing::debug!(
                module = "sentry/otlp",
                rejected = outcome.rejected,
                first_error = %outcome.first_rejection,
                "Rejected OTLP telemetry"
            );
        }
        Ok((outcome.rejected, outcome.first_rejection))
    }
}

fn record_admission(label: &str, result: Admission, outcome: &mut Outcome, count: &impl Fn(&str, &str)) {
    const REJECTED_MESSAGE: &str = "Sentry output admission failed";
    match result {
        Admission::Admitted => {
            count(label, RESULT_ADMITTED);
            outcome.may_have_side_effects = true;
        }
        Admission::Filtered => count(label, RESULT_FILTERED),
        Admission::Rejected | Admission::Unavailable => {
            count(label, RESULT_ADMISSION_REJECTED);
            outcome.reject(1, REJECTED_MESSAGE);
            outcome.retryable = outcome.retryable || result == Admission::Unavailable;
        }
        Admission::Incomplete => {
            count(label, RESULT_ADMISSION_INCOMPLETE);
            outcome.reject(1, REJECTED_MESSAGE);
            outcome.may_have_side_effects = true;
        }
        Admission::Unknown => {
            count(label, RESULT_ADMISSION_UNKNOWN);
            outcome.may_have_side_effects = true;
        }
    }
}

fn convert(source: &Source<'_>) -> Result<DecoratedEvent, String> {
    match source {
        Source::Log {
            resource,
            record,
            converter,
        } => {
            let record = new_record(*resource, record)?;
            let mut event = new_event(record.time_ns);
            (converter.convert)(&record, &mut event)?;
            Ok(event)
        }
        Source::Point {
            resource,
            scope,
            metric,
            index,
        } => datapoints::data_point_event(resource, scope, metric, *index),
    }
}

#[derive(Clone)]
struct Grpc(Arc<Inner>);

#[tonic::async_trait]
impl LogsService for Grpc {
    async fn export(
        &self,
        request: tonic::Request<ExportLogsServiceRequest>,
    ) -> Result<tonic::Response<ExportLogsServiceResponse>, tonic::Status> {
        let inner = self.0.clone();
        let req = request.into_inner();
        detached(move |cancel| Box::pin(async move { inner.receive_logs(req, &cancel).await }))
            .await
            .map(tonic::Response::new)
            .map_err(tonic::Status::unavailable)
    }
}

#[tonic::async_trait]
impl MetricsService for Grpc {
    async fn export(
        &self,
        request: tonic::Request<ExportMetricsServiceRequest>,
    ) -> Result<tonic::Response<ExportMetricsServiceResponse>, tonic::Status> {
        let inner = self.0.clone();
        let req = request.into_inner();
        detached(move |cancel| Box::pin(async move { inner.receive_metrics(req, &cancel).await }))
            .await
            .map(tonic::Response::new)
            .map_err(tonic::Status::unavailable)
    }
}
