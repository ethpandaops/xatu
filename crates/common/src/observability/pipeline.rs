use std::{
    sync::{
        Arc, LazyLock, Mutex, PoisonError, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, anyhow, bail};
use opentelemetry::{
    Context, KeyValue,
    trace::{Link, SpanKind, TraceContextExt, TraceId, TraceState, TracerProvider},
};
use opentelemetry_sdk::{
    Resource,
    error::OTelSdkResult,
    trace::{
        BatchSpanProcessor, Sampler, SamplingDecision, SamplingResult, SdkTracer, SdkTracerProvider,
        ShouldSample, Span, SpanData, SpanProcessor,
    },
};
use tracing::{Metadata, level_filters::LevelFilter, subscriber::Interest};
use tracing_subscriber::{
    Layer, Registry,
    layer::{self, Filter},
};

use super::{config::TracingConfig, exporter::exporter, propagation::propagator};

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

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

fn scoped_tracer(scope: &str) -> SdkTracer {
    PROVIDER.tracer(format!("{}/{scope}", crate::version::full()))
}

pub(super) static TRACER: LazyLock<SdkTracer> = LazyLock::new(|| scoped_tracer("observability"));
pub(super) static HTTP_TRACER: LazyLock<SdkTracer> = LazyLock::new(|| scoped_tracer("http"));
pub(super) static GRPC_TRACER: LazyLock<SdkTracer> = LazyLock::new(|| scoped_tracer("grpc"));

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
