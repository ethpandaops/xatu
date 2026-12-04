use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    sync::{
        Arc, LazyLock, Mutex, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use http_body_util::BodyExt as _;
use opentelemetry::{
    Context, InstrumentationScope, KeyValue,
    baggage::{BaggageExt, KeyValueMetadata},
    context::FutureExt,
    propagation::{Extractor, Injector, TextMapCompositePropagator, TextMapPropagator},
    trace::{Link, SpanKind, Status, TraceContextExt, TraceId, TraceState, Tracer, TracerProvider},
};
use opentelemetry_http::{Bytes, HttpClient, HttpError, Request, Response};
use opentelemetry_otlp::{Compression, RetryPolicy, SpanExporter, WithExportConfig, WithHttpConfig};
use opentelemetry_sdk::{
    Resource,
    error::OTelSdkResult,
    propagation::{BaggagePropagator, TraceContextPropagator},
    trace::{
        BatchSpanProcessor, Sampler, SamplingDecision, SamplingResult, SdkTracer, SdkTracerProvider,
        ShouldSample, Span, SpanData, SpanProcessor,
    },
};
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, ServerName, UnixTime},
};
use serde::{Deserialize, Serialize};
use tracing::{Metadata, level_filters::LevelFilter, subscriber::Interest};
use tracing_subscriber::{
    Layer, Registry,
    layer::{self, Filter},
};

/// `tracing.sampling` of every component config.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SamplingConfig {
    pub rate: f64,
}

impl Default for SamplingConfig {
    fn default() -> Self {
        Self { rate: 0.01 }
    }
}

/// `tracing.retry`: OTLP export retries. The YAML keys are the lowercased field names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct RetryConfig {
    pub enabled: bool,
    #[serde(rename = "initialinterval", with = "crate::duration")]
    pub initial_interval: Duration,
    #[serde(rename = "maxinterval", with = "crate::duration")]
    pub max_interval: Duration,
    #[serde(rename = "maxelapsedtime", with = "crate::duration")]
    pub max_elapsed_time: Duration,
}

/// `tracing.tls`: TLS client settings (lowercased field names). `minversion` and `maxversion` are TLS
/// protocol numbers: 771 (`0x0303`) for TLS 1.2 and 772 (`0x0304`) for TLS 1.3. `servername` is the
/// name the collector's certificate is verified against instead of the endpoint's host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TlsConfig {
    #[serde(rename = "insecureskipverify")]
    pub insecure_skip_verify: bool,
    #[serde(rename = "servername")]
    pub server_name: String,
    #[serde(rename = "minversion")]
    pub min_version: u16,
    #[serde(rename = "maxversion")]
    pub max_version: u16,
}

/// The `tracing:` block shared by every component.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct TracingConfig {
    pub enabled: bool,
    pub endpoint: String,
    #[serde(rename = "urlPath")]
    pub url_path: String,
    #[serde(with = "crate::duration")]
    pub timeout: Duration,
    pub compression: bool,
    pub headers: BTreeMap<String, String>,
    pub insecure: bool,
    pub retry: Option<RetryConfig>,
    pub tls: Option<TlsConfig>,
    pub sampling: SamplingConfig,
}

impl Default for TracingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: String::new(),
            url_path: String::new(),
            timeout: Duration::from_secs(15),
            compression: true,
            headers: BTreeMap::new(),
            insecure: false,
            retry: None,
            tls: None,
            sampling: SamplingConfig::default(),
        }
    }
}

impl TracingConfig {
    /// Validates the block; components wrap the error as `invalid tracing config: {e}`.
    pub fn validate(&self) -> Result<()> {
        let r = self.sampling.rate;
        if !r.is_finite() || !(0.0..=1.0).contains(&r) {
            bail!(
                "sampling.rate must be a finite number between 0 and 1, got {}",
                format_rate(r)
            );
        }
        Ok(())
    }
}

/// [`TracingConfig`] for configs that reject unknown fields (consumoor's): an
/// unknown key anywhere in the block is an error, except under `tls`, where
/// TLS client fields this block does not use are accepted and ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct StrictTracingConfig(pub TracingConfig);

impl<'de> Deserialize<'de> for StrictTracingConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut unknown = None;
        let config = serde_ignored::deserialize(deserializer, |path| {
            let path = path
                .to_string()
                .split('.')
                .filter(|segment| *segment != "?")
                .collect::<Vec<_>>()
                .join(".");
            if !path.starts_with("tls.") && unknown.is_none() {
                unknown = Some(path);
            }
        })?;
        match unknown
            .as_deref()
            .map(|path| path.rsplit_once('.').unwrap_or(("", path)))
        {
            Some(("", key)) => Err(serde::de::Error::custom(format!("unknown field `{key}`"))),
            Some((parent, key)) => Err(serde::de::Error::custom(format!(
                "{parent}: unknown field `{key}`"
            ))),
            None => Ok(Self(config)),
        }
    }
}

impl std::ops::Deref for StrictTracingConfig {
    type Target = TracingConfig;

    fn deref(&self) -> &TracingConfig {
        &self.0
    }
}

fn format_rate(v: f64) -> String {
    if v.is_nan() {
        "NaN".into()
    } else if v.is_infinite() {
        if v > 0.0 { "+Inf" } else { "-Inf" }.into()
    } else {
        format!("{v:.6}")
    }
}

const DEFAULT_EXPORT_TIMEOUT: Duration = Duration::from_secs(10);
const BATCH_EXPORT_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
const OTELHTTP_SCOPE: &str = "go.opentelemetry.io/contrib/instrumentation/net/http/otelhttp";
const OTELGRPC_SCOPE: &str = "go.opentelemetry.io/contrib/instrumentation/google.golang.org/grpc/otelgrpc";
const OTEL_CONTRIB_VERSION: &str = "0.70.0";

static ENABLED: AtomicBool = AtomicBool::new(false);

struct Pipeline {
    processor: BatchSpanProcessor,
    sampler: Sampler,
    service_name: String,
    config: TracingConfig,
}

static PIPELINE: RwLock<Option<Arc<Pipeline>>> = RwLock::new(None);
static ACTIVE_GUARDS: Mutex<usize> = Mutex::new(0);

fn pipeline() -> Option<Arc<Pipeline>> {
    PIPELINE.read().unwrap_or_else(PoisonError::into_inner).clone()
}

#[derive(Debug, Clone)]
struct Deferred;

impl SpanProcessor for Deferred {
    fn on_start(&self, span: &mut Span, cx: &Context) {
        if let Some(p) = pipeline() {
            p.processor.on_start(span, cx);
        }
    }

    fn on_end(&self, span: SpanData) {
        if let Some(p) = pipeline() {
            p.processor.on_end(span);
        }
    }

    fn force_flush(&self) -> OTelSdkResult {
        pipeline().map_or(Ok(()), |p| p.processor.force_flush())
    }

    fn shutdown_with_timeout(&self, timeout: Duration) -> OTelSdkResult {
        pipeline().map_or(Ok(()), |p| p.processor.shutdown_with_timeout(timeout))
    }
}

impl ShouldSample for Deferred {
    fn should_sample(
        &self,
        parent_context: Option<&Context>,
        trace_id: TraceId,
        name: &str,
        span_kind: &SpanKind,
        attributes: &[KeyValue],
        links: &[Link],
    ) -> SamplingResult {
        match pipeline() {
            Some(p) => p
                .sampler
                .should_sample(parent_context, trace_id, name, span_kind, attributes, links),
            None => SamplingResult {
                decision: SamplingDecision::Drop,
                attributes: Vec::new(),
                trace_state: TraceState::default(),
            },
        }
    }
}

static PROVIDER: LazyLock<SdkTracerProvider> = LazyLock::new(|| {
    SdkTracerProvider::builder()
        .with_span_processor(Deferred)
        .with_sampler(Deferred)
        .build()
});

fn scoped_tracer(name: String, version: Option<&'static str>) -> SdkTracer {
    let mut scope = InstrumentationScope::builder(name);
    if let Some(v) = version {
        scope = scope.with_version(v);
    }
    PROVIDER.tracer_with_scope(scope.build())
}

static TRACER: LazyLock<SdkTracer> =
    LazyLock::new(|| scoped_tracer(format!("{}/observability", crate::version::full()), None));
static HTTP_TRACER: LazyLock<SdkTracer> =
    LazyLock::new(|| scoped_tracer(OTELHTTP_SCOPE.into(), Some(OTEL_CONTRIB_VERSION)));
static GRPC_TRACER: LazyLock<SdkTracer> =
    LazyLock::new(|| scoped_tracer(OTELGRPC_SCOPE.into(), Some(OTEL_CONTRIB_VERSION)));

fn propagator() -> TextMapCompositePropagator {
    TextMapCompositePropagator::new(vec![
        Box::new(TraceContextPropagator::new()),
        Box::new(BaggagePropagator::new()),
    ])
}

static PROPAGATOR: LazyLock<TextMapCompositePropagator> = LazyLock::new(propagator);

/// Whether `setup` enabled tracing. Every tracing code path checks this first,
/// so a disabled component pays one relaxed atomic load.
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// The components' tracer, with scope `Xatu/<version>/observability`.
pub fn tracer() -> &'static SdkTracer {
    &TRACER
}

/// Flushes and shuts the trace pipeline down (5 s budget) when the last
/// active guard is dropped. A later [`setup`] starts a new pipeline.
#[must_use = "dropping the last guard shuts tracing down"]
pub struct Guard {
    active: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut guards = ACTIVE_GUARDS.lock().unwrap_or_else(PoisonError::into_inner);
        *guards = guards.saturating_sub(1);
        if *guards > 0 {
            return;
        }
        ENABLED.store(false, Ordering::Relaxed);
        let Some(pipeline) = PIPELINE.write().unwrap_or_else(PoisonError::into_inner).take() else {
            return;
        };
        if let Err(e) = pipeline.processor.shutdown_with_timeout(SHUTDOWN_TIMEOUT) {
            tracing::warn!(error = %e, "observability shutdown reported errors");
        }
    }
}

/// When `config.enabled`, exports spans over OTLP/HTTP
/// with a parent-based ratio sampler at `sampling.rate`, installs the W3C trace
/// context and baggage propagators, and enables spans from `xatu*` crates'
/// `tracing` spans. Keep the guard alive for the life of the component.
///
/// Every later call in the same process while a guard is alive, such as another
/// service under `xatu run`, validates its own config and then shares the
/// pipeline the first call created (its exporter, sampling and service name), so
/// all services' spans keep being exported until the last guard is dropped. A
/// call after the last guard was dropped, such as a restarted service, starts a
/// new pipeline from its own config.
pub fn setup(config: &TracingConfig, service_name: &str, service_version: &str) -> Result<Guard> {
    if !config.enabled {
        return Ok(Guard { active: false });
    }
    tracing::info!("OTel tracing enabled");
    if config.insecure && config.tls.is_some() {
        bail!(
            "create trace provider: creating OTLP trace exporter: insecure HTTP endpoint cannot use TLS client configuration"
        );
    }
    let exporter =
        exporter(config).map_err(|e| anyhow!("create trace provider: creating OTLP trace exporter: {e}"))?;
    let mut guards = ACTIVE_GUARDS.lock().unwrap_or_else(PoisonError::into_inner);
    let mut active = PIPELINE.write().unwrap_or_else(PoisonError::into_inner);
    match active.as_deref() {
        Some(shared) if shared.service_name != service_name || shared.config != *config => {
            tracing::warn!(
                service = service_name,
                tracing_service = shared.service_name,
                "Tracing is already running in this process; this service's spans use its exporter, sampling and service name"
            );
        }
        Some(_) => {}
        None => {
            let resource = Resource::builder()
                .with_service_name(service_name.to_string())
                .with_attribute(KeyValue::new("service.version", service_version.to_string()))
                .build();
            let mut processor = BatchSpanProcessor::builder(exporter).build();
            processor.set_resource(&resource);
            let sampler = Sampler::ParentBased(Box::new(Sampler::TraceIdRatioBased(config.sampling.rate)));
            *active = Some(Arc::new(Pipeline {
                processor,
                sampler,
                service_name: service_name.to_string(),
                config: config.clone(),
            }));
        }
    }
    drop(active);
    *guards += 1;
    drop(guards);
    opentelemetry::global::set_text_map_propagator(propagator());
    opentelemetry::global::set_tracer_provider(PROVIDER.clone());
    ENABLED.store(true, Ordering::Relaxed);
    tracing::callsite::rebuild_interest_cache();
    Ok(Guard { active: true })
}

fn endpoint_url(config: &TracingConfig) -> Option<String> {
    let scheme = if config.insecure { "http" } else { "https" };
    let path = match config.url_path.as_str() {
        "" => "/v1/traces".to_string(),
        p if p.starts_with('/') => p.to_string(),
        p => format!("/{p}"),
    };
    if !config.endpoint.is_empty() {
        return Some(format!("{scheme}://{}{path}", config.endpoint));
    }
    let from_env = [
        "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
        "OTEL_EXPORTER_OTLP_ENDPOINT",
    ]
    .iter()
    .any(|v| std::env::var(v).is_ok_and(|s| !s.is_empty()));
    (!from_env).then(|| format!("{scheme}://localhost:4318{path}"))
}

fn exporter(config: &TracingConfig) -> Result<SpanExporter> {
    let attempt_timeout = if config.timeout.is_zero() {
        DEFAULT_EXPORT_TIMEOUT
    } else {
        config.timeout
    };
    let mut client = reqwest::blocking::Client::builder().timeout(attempt_timeout);
    match &config.tls {
        Some(tls) if !tls.server_name.is_empty() && !tls.insecure_skip_verify => {
            client = client.use_preconfigured_tls(verifying_server_name(tls)?);
        }
        Some(tls) => {
            client = client.danger_accept_invalid_certs(tls.insecure_skip_verify);
            if let Some(v) = tls_version(tls.min_version) {
                client = client.min_tls_version(v);
            }
            if let Some(v) = tls_version(tls.max_version) {
                client = client.max_tls_version(v);
            }
        }
        None => {}
    }
    let client = std::thread::spawn(move || client.build())
        .join()
        .map_err(|_| anyhow!("failed to build the OTLP HTTP client"))??;
    let retry = config.retry.clone().filter(|r| r.enabled).unwrap_or(RetryConfig {
        enabled: true,
        initial_interval: Duration::from_secs(5),
        max_interval: Duration::from_secs(30),
        max_elapsed_time: Duration::from_secs(60),
    });
    let budget = if retry.max_elapsed_time.is_zero() {
        BATCH_EXPORT_TIMEOUT
    } else {
        retry.max_elapsed_time.min(BATCH_EXPORT_TIMEOUT)
    };
    let policy = RetryPolicy::recommended()
        .with_max_retries(usize::MAX)
        .with_initial_delay(retry.initial_interval)
        .with_max_delay(retry.max_interval)
        .with_max_jitter(retry.initial_interval / 2);
    let mut builder = SpanExporter::builder()
        .with_http()
        .with_http_client(OtlpClient(client))
        .with_timeout(budget)
        .with_retry_policy(policy);
    if let Some(url) = endpoint_url(config) {
        builder = builder.with_endpoint(url);
    }
    if !config.headers.is_empty() {
        builder = builder.with_headers(config.headers.clone().into_iter().collect());
    }
    if config.compression {
        builder = builder.with_compression(Compression::Gzip);
    }
    Ok(builder.build()?)
}

fn verifying_server_name(tls: &TlsConfig) -> Result<rustls::ClientConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = Arc::new(rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    });
    let verifier =
        rustls::client::WebPkiServerVerifier::builder_with_provider(roots, provider.clone()).build()?;
    let name = ServerName::try_from(tls.server_name.clone())
        .map_err(|e| anyhow!("tls.servername {:?}: {e}", tls.server_name))?;
    let versions: Vec<&'static rustls::SupportedProtocolVersion> = [
        (0x0303, &rustls::version::TLS12),
        (0x0304, &rustls::version::TLS13),
    ]
    .into_iter()
    .filter(|(v, _)| tls_version(tls.min_version).is_none() || *v >= tls.min_version)
    .filter(|(v, _)| tls_version(tls.max_version).is_none() || *v <= tls.max_version)
    .map(|(_, version)| version)
    .collect();
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&versions)?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(VerifyAs { name, verifier }))
        .with_no_client_auth())
}

#[derive(Debug)]
struct VerifyAs {
    name: ServerName<'static>,
    verifier: Arc<rustls::client::WebPkiServerVerifier>,
}

impl ServerCertVerifier for VerifyAs {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.verifier
            .verify_server_cert(end_entity, intermediates, &self.name, ocsp_response, now)
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.verifier.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.verifier.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.verifier.supported_verify_schemes()
    }
}

fn tls_version(version: u16) -> Option<reqwest::tls::Version> {
    match version {
        0x0303 => Some(reqwest::tls::Version::TLS_1_2),
        0x0304 => Some(reqwest::tls::Version::TLS_1_3),
        _ => None,
    }
}

// The OTLP exporter runs on the SDK's batch thread, outside any Tokio runtime, so it needs a blocking client.
#[derive(Debug)]
struct OtlpClient(reqwest::blocking::Client);

#[async_trait]
impl HttpClient for OtlpClient {
    async fn send_bytes(&self, request: Request<Bytes>) -> Result<Response<Bytes>, HttpError> {
        let (parts, body) = request.into_parts();
        let rsp = self
            .0
            .request(parts.method, parts.uri.to_string())
            .headers(parts.headers)
            .body(body.to_vec())
            .send()
            .map_err(reqwest::Error::without_url)?;
        let mut out = Response::builder().status(rsp.status());
        if let Some(headers) = out.headers_mut() {
            headers.extend(rsp.headers().clone());
        }
        Ok(out.body(rsp.bytes()?)?)
    }
}

struct SpanFilter;

fn traced(meta: &Metadata<'_>) -> bool {
    enabled()
        && meta.is_span()
        && meta.target().starts_with("xatu")
        && meta.target() != crate::logging::CONTEXT_TARGET
}

impl<S> Filter<S> for SpanFilter {
    fn enabled(&self, meta: &Metadata<'_>, _: &layer::Context<'_, S>) -> bool {
        traced(meta)
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        if traced(meta) {
            Interest::always()
        } else {
            Interest::never()
        }
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(if enabled() {
            LevelFilter::TRACE
        } else {
            LevelFilter::OFF
        })
    }
}

pub(crate) fn layer() -> impl Layer<Registry> + Send + Sync {
    tracing_opentelemetry::layer()
        .with_tracer(TRACER.clone())
        .with_location(false)
        .with_threads(false)
        .with_target(false)
        .with_tracked_inactivity(false)
        .with_filter(SpanFilter)
}

pub(crate) fn log_fields() -> Option<(String, String)> {
    if !enabled() {
        return None;
    }
    Context::map_current(|cx| {
        let span = cx.span();
        let sc = span.span_context();
        sc.is_valid()
            .then(|| (sc.trace_id().to_string(), sc.span_id().to_string()))
    })
}

/// The active span context and baggage,
/// detached from the span itself, or `None` when there is nothing to propagate.
pub fn current_context() -> Option<Context> {
    if !enabled() {
        return None;
    }
    Context::map_current(|cx| {
        let span = cx.span();
        let sc = span.span_context();
        let baggage = cx.baggage();
        if !sc.is_valid() && baggage.is_empty() {
            return None;
        }
        let mut out = Context::new();
        if sc.is_valid() {
            out = out.with_remote_span_context(sc.clone());
        }
        if !baggage.is_empty() {
            out = out.with_baggage(
                baggage
                    .iter()
                    .map(|(k, (v, m))| KeyValueMetadata::new(k.clone(), v.clone(), m.clone()))
                    .collect::<Vec<_>>(),
            );
        }
        Some(out)
    })
}

/// Writes `cx` as W3C `traceparent`/`tracestate` and `baggage` entries.
pub fn inject(cx: &Context, carrier: &mut dyn Injector) {
    PROPAGATOR.inject_context(cx, &mut SkipEmptyTracestate(carrier));
}

/// Drops the empty `tracestate` header the W3C propagator writes for a span without trace state.
struct SkipEmptyTracestate<'a>(&'a mut dyn Injector);

impl Injector for SkipEmptyTracestate<'_> {
    fn set(&mut self, key: &str, value: String) {
        if key != "tracestate" || !value.is_empty() {
            self.0.set(key, value);
        }
    }
}

/// Reads W3C trace context and baggage; empty when tracing is disabled.
pub fn extract(carrier: &dyn Extractor) -> Context {
    if !enabled() {
        return Context::new();
    }
    PROPAGATOR.extract(carrier)
}

struct MetadataExtractor<'a>(&'a tonic::metadata::MetadataMap);

impl Extractor for MetadataExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|v| v.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0
            .keys()
            .map(|k| match k {
                tonic::metadata::KeyRef::Ascii(k) => k.as_str(),
                tonic::metadata::KeyRef::Binary(k) => k.as_str(),
            })
            .collect()
    }
}

/// The remote parent carried in incoming gRPC metadata (what otelgrpc's server handler extracts).
pub fn extract_grpc(metadata: &tonic::metadata::MetadataMap) -> Context {
    extract(&MetadataExtractor(metadata))
}

struct HeaderExtractor<'a>(&'a axum::http::HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|v| v.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(axum::http::HeaderName::as_str).collect()
    }
}

/// The remote parent carried in incoming HTTP headers.
pub fn extract_http(headers: &axum::http::HeaderMap) -> Context {
    extract(&HeaderExtractor(headers))
}

/// Makes `parent` (from `extract_grpc` or `extract_http`) the parent of a `tracing`
/// span, as otelgrpc's server handler parents its span on the caller's.
pub fn set_parent(span: &tracing::Span, parent: Context) {
    if enabled() {
        let _ = tracing_opentelemetry::OpenTelemetrySpanExt::set_parent(span, parent);
    }
}

/// otelgrpc's server stats handler as axum middleware for a tonic router
/// (`.layer(axum::middleware::from_fn(observability::grpc_server))`): a server span
/// named after the full method, parented on the caller's trace context from the
/// request metadata and current while the handler runs, so events written from it
/// carry the trace to the sinks. The span ends with the call's gRPC status, from
/// the response headers or, once the body has been sent, its trailers.
pub async fn grpc_server(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    if !enabled() {
        return next.run(req).await;
    }
    let path = req.uri().path();
    let (name, mut attributes) = match path.strip_prefix('/') {
        Some(name) => (
            name.to_string(),
            vec![KeyValue::new("rpc.method", name.to_string())],
        ),
        None => (path.to_string(), Vec::new()),
    };
    attributes.push(KeyValue::new("rpc.system.name", "grpc"));
    if let Some(local) = req
        .extensions()
        .get::<tonic::transport::server::TcpConnectInfo>()
        .and_then(tonic::transport::server::TcpConnectInfo::local_addr)
    {
        attributes.push(KeyValue::new("server.address", local.ip().to_string()));
        attributes.push(KeyValue::new("server.port", i64::from(local.port())));
    }
    let parent = extract_http(req.headers());
    let span = GRPC_TRACER
        .span_builder(name)
        .with_kind(SpanKind::Server)
        .with_attributes(attributes)
        .start_with_context(&*GRPC_TRACER, &parent);
    let cx = parent.with_span(span);
    let res = next.run(req).with_context(cx.clone()).await;
    if let Some(status) = tonic::Status::from_header_map(res.headers()) {
        end_grpc_server_span(&cx, Some(&status));
        return res;
    }
    let (parts, body) = res.into_parts();
    let mut cx = Some(cx);
    let body = body.map_frame(move |frame| {
        if frame.is_trailers()
            && let Some(cx) = cx.take()
        {
            end_grpc_server_span(
                &cx,
                frame
                    .trailers_ref()
                    .and_then(tonic::Status::from_header_map)
                    .as_ref(),
            );
        }
        frame
    });
    axum::response::Response::from_parts(parts, axum::body::Body::new(body))
}

fn end_grpc_server_span(cx: &Context, status: Option<&tonic::Status>) {
    let span = cx.span();
    let code = status.map_or(tonic::Code::Ok, tonic::Status::code);
    if matches!(
        code,
        tonic::Code::Unknown
            | tonic::Code::DeadlineExceeded
            | tonic::Code::Unimplemented
            | tonic::Code::Internal
            | tonic::Code::Unavailable
            | tonic::Code::DataLoss
    ) {
        span.set_status(Status::error(
            status.map_or_else(String::new, |s| s.message().to_string()),
        ));
    }
    span.set_attribute(KeyValue::new("rpc.response.status_code", grpc_canonical(code)));
    span.end();
}

/// otelhttp's server handler as axum middleware (`Router::layer(axum::middleware::from_fn(..))`):
/// a server span named `METHOD /route` (or `METHOD` for an unmatched path), parented on
/// the caller's trace context from the request headers and current while the handler runs.
pub async fn http_server(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::body::HttpBody as _;

    if !enabled() {
        return next.run(req).await;
    }
    let headers = req.headers();
    let method = req.method().as_str();
    let known = matches!(
        method,
        "CONNECT" | "DELETE" | "GET" | "HEAD" | "OPTIONS" | "PATCH" | "POST" | "PUT" | "TRACE"
    );
    let route = req
        .extensions()
        .get::<axum::extract::MatchedPath>()
        .map(|p| p.as_str().to_string());
    let name = match (&route, known) {
        (Some(route), true) => format!("{method} {route}"),
        (Some(route), false) => format!("HTTP {route}"),
        (None, true) => method.to_string(),
        (None, false) => "HTTP".to_string(),
    };
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .or_else(|| req.uri().authority().map(axum::http::uri::Authority::as_str))
        .unwrap_or_default();
    let (server, port) = split_host_port(host);
    let mut attributes = vec![
        KeyValue::new("server.address", server.to_string()),
        KeyValue::new(
            "http.request.method",
            if known {
                method.to_string()
            } else {
                "_OTHER".to_string()
            },
        ),
        KeyValue::new("url.scheme", "http"),
    ];
    if let Some(port) = port.filter(|p| *p != 80) {
        attributes.push(KeyValue::new("server.port", i64::from(port)));
    }
    if !known {
        attributes.push(KeyValue::new("http.request.method_original", method.to_string()));
    }
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0);
    if let Some(peer) = peer {
        attributes.push(KeyValue::new("network.peer.address", peer.ip().to_string()));
        attributes.push(KeyValue::new("network.peer.port", i64::from(peer.port())));
    }
    if let Some(agent) = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|h| h.to_str().ok())
        .filter(|a| !a.is_empty())
    {
        attributes.push(KeyValue::new("user_agent.original", agent.to_string()));
    }
    let forwarded = headers
        .get("x-forwarded-for")
        .and_then(|h| h.to_str().ok())
        .map(|f| f.split(',').next().unwrap_or_default().to_string())
        .filter(|f| !f.is_empty());
    if let Some(client) = forwarded.or_else(|| peer.map(|p| p.ip().to_string())) {
        attributes.push(KeyValue::new("client.address", client));
    }
    if !req.uri().path().is_empty() {
        attributes.push(KeyValue::new("url.path", req.uri().path().to_string()));
    }
    let version = match req.version() {
        axum::http::Version::HTTP_09 => "0.9",
        axum::http::Version::HTTP_10 => "1.0",
        axum::http::Version::HTTP_2 => "2",
        axum::http::Version::HTTP_3 => "3",
        _ => "1.1",
    };
    attributes.push(KeyValue::new("network.protocol.version", version));
    let read = req.body().size_hint().exact().unwrap_or_default();
    let parent = extract_http(headers);
    let span = HTTP_TRACER
        .span_builder(name)
        .with_kind(SpanKind::Server)
        .with_attributes(attributes)
        .start_with_context(&*HTTP_TRACER, &parent);
    let cx = parent.with_span(span);
    let res = next.run(req).with_context(cx.clone()).await;
    let span = cx.span();
    let status = res.status().as_u16();
    if status >= 500 {
        span.set_status(Status::error(""));
    }
    if read > 0 {
        span.set_attribute(KeyValue::new("http.request.body.size", read as i64));
    }
    if let Some(written) = res.body().size_hint().exact().filter(|n| *n > 0) {
        span.set_attribute(KeyValue::new("http.response.body.size", written as i64));
    }
    span.set_attribute(KeyValue::new("http.response.status_code", i64::from(status)));
    span.end();
    res
}

fn split_host_port(host: &str) -> (&str, Option<u16>) {
    let (name, port) = match host.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((name, rest)) => (name, rest.strip_prefix(':')),
            None => (host, None),
        },
        None => match host.rsplit_once(':') {
            Some((name, port)) => (name, Some(port)),
            None => (host, None),
        },
    };
    (name, port.and_then(|p| p.parse().ok()))
}

#[derive(Default)]
pub(crate) struct Carrier(pub(crate) Vec<(String, String)>);

impl Injector for Carrier {
    fn set(&mut self, key: &str, value: String) {
        if let Some(entry) = self.0.iter_mut().find(|(k, _)| k == key) {
            entry.1 = value;
        } else {
            self.0.push((key.to_string(), value));
        }
    }
}

pub(crate) fn injected(cx: &Context) -> Vec<(String, String)> {
    let mut carrier = Carrier::default();
    inject(cx, &mut carrier);
    carrier.0
}

pub(crate) struct ExportSpan(Option<Context>);

impl ExportSpan {
    pub(crate) fn start(name: &'static str, num_events: usize) -> Self {
        if !enabled() {
            return Self(None);
        }
        let span = TRACER
            .span_builder(name)
            .with_attributes([KeyValue::new("num_events", num_events as i64)])
            .start_with_context(&*TRACER, &Context::new());
        Self(Some(Context::new().with_span(span)))
    }

    pub(crate) async fn active<F: Future>(&self, fut: F) -> F::Output {
        match &self.0 {
            Some(cx) => fut.with_context(cx.clone()).await,
            None => fut.await,
        }
    }

    pub(crate) fn record<T>(&self, result: &Result<T>) {
        if let (Some(cx), Err(e)) = (&self.0, result) {
            cx.span().set_status(Status::error(e.to_string()));
        }
    }
}

pub(crate) fn group_by_propagation<T>(items: &[Arc<T>], contexts: &[Context]) -> Vec<(Context, Vec<Arc<T>>)> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut groups: Vec<(Context, Vec<Arc<T>>)> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let cx = contexts.get(i).cloned().unwrap_or_default();
        let key = group_key(&cx);
        let at = *index.entry(key).or_insert_with(|| {
            groups.push((cx, Vec::new()));
            groups.len() - 1
        });
        groups[at].1.push(item.clone());
    }
    groups
}

fn group_key(cx: &Context) -> String {
    let span = cx.span();
    let sc = span.span_context();
    let mut baggage: Vec<String> = cx
        .baggage()
        .iter()
        .map(|(k, (v, m))| format!("{k}={v};{}", m.as_str()))
        .collect();
    baggage.sort_unstable();
    format!(
        "{}\0{}\0{:02x}\0{}\0{}\0{}",
        sc.trace_id(),
        sc.span_id(),
        sc.trace_flags().to_u8(),
        sc.is_remote(),
        sc.trace_state().header(),
        baggage.join("\0")
    )
}

pub(crate) fn join_errors(errors: &[anyhow::Error]) -> Result<()> {
    if errors.is_empty() {
        return Ok(());
    }
    Err(anyhow!(
        errors
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    ))
}

pub(crate) fn http_client_context(parent: Option<&Context>, url: &reqwest::Url) -> Option<Context> {
    if !enabled() {
        return None;
    }
    let parent = parent.cloned().unwrap_or_default();
    let attributes = vec![
        KeyValue::new("http.request.method", "POST"),
        KeyValue::new("url.full", crate::redact::origin(url.as_str())),
        KeyValue::new("server.address", url.host_str().unwrap_or_default().to_string()),
        KeyValue::new(
            "server.port",
            i64::from(url.port_or_known_default().unwrap_or_default()),
        ),
        KeyValue::new("network.protocol.version", "1.1"),
    ];
    let span = HTTP_TRACER
        .span_builder("HTTP POST")
        .with_kind(SpanKind::Client)
        .with_attributes(attributes)
        .start_with_context(&*HTTP_TRACER, &parent);
    Some(parent.with_span(span))
}

pub(crate) fn http_client_response(
    cx: Option<&Context>,
    result: std::result::Result<(u16, &'static str), &reqwest::Error>,
) {
    let Some(cx) = cx else { return };
    let span = cx.span();
    match result {
        Ok((status, version)) => {
            span.set_attribute(KeyValue::new("http.response.status_code", i64::from(status)));
            span.set_attribute(KeyValue::new("network.protocol.version", version));
            if !(100..400).contains(&status) {
                span.set_attribute(KeyValue::new("error.type", status.to_string()));
                span.set_status(Status::error(""));
            }
        }
        Err(e) => {
            let error_type = if e.is_connect() { "*net.OpError" } else { "_OTHER" };
            span.set_attribute(KeyValue::new("error.type", error_type));
            span.set_status(Status::error(e.to_string()));
        }
    }
}

pub(crate) fn grpc_client_context(parent: Option<&Context>, full_method: &str) -> Option<Context> {
    if !enabled() {
        return None;
    }
    let parent = parent.cloned().unwrap_or_default();
    let span = GRPC_TRACER
        .span_builder(full_method.to_string())
        .with_kind(SpanKind::Client)
        .with_attributes([
            KeyValue::new("rpc.system.name", "grpc"),
            KeyValue::new("rpc.method", full_method.to_string()),
        ])
        .start_with_context(&*GRPC_TRACER, &parent);
    Some(parent.with_span(span))
}

pub(crate) fn grpc_client_end(
    cx: Option<&Context>,
    peer: Option<&(String, u16)>,
    code: tonic::Code,
    message: &str,
) {
    let Some(cx) = cx else { return };
    let span = cx.span();
    if let Some((host, port)) = peer {
        span.set_attribute(KeyValue::new("server.address", host.clone()));
        span.set_attribute(KeyValue::new("server.port", i64::from(*port)));
    }
    if code != tonic::Code::Ok {
        span.set_status(Status::error(message.to_string()));
    }
    span.set_attribute(KeyValue::new("rpc.response.status_code", grpc_canonical(code)));
}

fn grpc_canonical(code: tonic::Code) -> &'static str {
    use tonic::Code;
    match code {
        Code::Ok => "OK",
        Code::Cancelled => "CANCELLED",
        Code::Unknown => "UNKNOWN",
        Code::InvalidArgument => "INVALID_ARGUMENT",
        Code::DeadlineExceeded => "DEADLINE_EXCEEDED",
        Code::NotFound => "NOT_FOUND",
        Code::AlreadyExists => "ALREADY_EXISTS",
        Code::PermissionDenied => "PERMISSION_DENIED",
        Code::ResourceExhausted => "RESOURCE_EXHAUSTED",
        Code::FailedPrecondition => "FAILED_PRECONDITION",
        Code::Aborted => "ABORTED",
        Code::OutOfRange => "OUT_OF_RANGE",
        Code::Unimplemented => "UNIMPLEMENTED",
        Code::Internal => "INTERNAL",
        Code::Unavailable => "UNAVAILABLE",
        Code::DataLoss => "DATA_LOSS",
        Code::Unauthenticated => "UNAUTHENTICATED",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn otlp_export_errors_leave_out_the_endpoint() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = closed.local_addr().unwrap().port();
        drop(closed);
        let request = Request::builder()
            .method("POST")
            .uri(format!(
                "http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET?key=QUERYSECRET"
            ))
            .body(Bytes::new())
            .unwrap();
        let client = OtlpClient(reqwest::blocking::Client::new());
        let err = futures::executor::block_on(client.send_bytes(request)).unwrap_err();
        let err = format!("{:#}", anyhow!(err));
        for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
            assert!(!err.contains(secret), "{secret} in {err}");
        }
    }

    #[test]
    fn config_defaults_and_keys() {
        let c: TracingConfig = serde_yaml::from_str("enabled: true\n").unwrap();
        assert_eq!(c.timeout, Duration::from_secs(15));
        assert!(c.compression);
        assert!((c.sampling.rate - 0.01).abs() < f64::EPSILON);
        let c: TracingConfig = serde_yaml::from_str(
            "urlPath: /otlp\nretry:\n  enabled: true\n  initialinterval: 2s\n  maxinterval: 10s\n  maxelapsedtime: 30s\ntls:\n  insecureskipverify: true\n  minversion: 771\nsampling:\n  rate: 0.5\n",
        )
        .unwrap();
        assert_eq!(c.url_path, "/otlp");
        assert_eq!(c.retry.unwrap().max_elapsed_time, Duration::from_secs(30));
        assert!(c.tls.unwrap().insecure_skip_verify);
    }

    #[test]
    fn strict_config_rejects_unknown_keys() {
        let c: StrictTracingConfig =
            serde_yaml::from_str("enabled: true\nsampling:\n  rate: 0.5\ntls:\n  nextprotos: [h2]\n")
                .unwrap();
        assert!(c.enabled);
        assert!((c.sampling.rate - 0.5).abs() < f64::EPSILON);
        for (yaml, want) in [
            ("bogus: 1\n", "unknown field `bogus`"),
            ("sampling:\n  bogus: 1\n", "sampling: unknown field `bogus`"),
            ("retry:\n  bogus: 1\n", "retry: unknown field `bogus`"),
        ] {
            let err = serde_yaml::from_str::<StrictTracingConfig>(yaml)
                .unwrap_err()
                .to_string();
            assert!(err.contains(want), "{err}");
        }
    }

    #[test]
    fn sampling_rate_must_be_between_0_and_1() {
        for (rate, msg) in [
            (1.5, "got 1.500000"),
            (-0.1, "got -0.100000"),
            (f64::NAN, "got NaN"),
            (f64::INFINITY, "got +Inf"),
        ] {
            let c = TracingConfig {
                sampling: SamplingConfig { rate },
                ..TracingConfig::default()
            };
            let err = c.validate().unwrap_err().to_string();
            assert!(err.starts_with("sampling.rate must be a finite number between 0 and 1"));
            assert!(err.ends_with(msg), "{err}");
        }
        assert!(TracingConfig::default().validate().is_ok());
    }

    #[test]
    fn endpoint_scheme_and_path_rules() {
        let mut c = TracingConfig {
            endpoint: "tempo:4318".into(),
            ..TracingConfig::default()
        };
        assert_eq!(endpoint_url(&c).unwrap(), "https://tempo:4318/v1/traces");
        c.insecure = true;
        c.url_path = "otlp/v1/traces".into();
        assert_eq!(endpoint_url(&c).unwrap(), "http://tempo:4318/otlp/v1/traces");
    }

    #[test]
    fn groups_items_by_trace_context_in_first_seen_order() {
        let sc = |n: u8| {
            opentelemetry::trace::SpanContext::new(
                TraceId::from_bytes([n; 16]),
                opentelemetry::trace::SpanId::from_bytes([n; 8]),
                opentelemetry::trace::TraceFlags::SAMPLED,
                false,
                TraceState::default(),
            )
        };
        let a = Context::new().with_remote_span_context(sc(1));
        let b = Context::new().with_remote_span_context(sc(2));
        let items: Vec<Arc<u32>> = (0..4).map(Arc::new).collect();
        let groups = group_by_propagation(&items, &[a.clone(), b, a, Context::new()]);
        let ids: Vec<Vec<u32>> = groups
            .iter()
            .map(|(_, g)| g.iter().map(|i| **i).collect())
            .collect();
        assert_eq!(ids, vec![vec![0, 2], vec![1], vec![3]]);
        let headers = injected(&groups[0].0);
        assert_eq!(
            headers,
            vec![(
                "traceparent".to_string(),
                "00-01010101010101010101010101010101-0101010101010101-01".to_string()
            )]
        );
        assert_eq!(injected(&groups[2].0), Vec::<(String, String)>::new());
    }
}
