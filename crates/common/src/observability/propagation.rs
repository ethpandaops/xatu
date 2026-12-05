use std::sync::LazyLock;

use opentelemetry::{
    Context,
    baggage::{BaggageExt, KeyValueMetadata},
    propagation::{Extractor, Injector, TextMapCompositePropagator, TextMapPropagator},
    trace::TraceContextExt,
};
use opentelemetry_sdk::propagation::{BaggagePropagator, TraceContextPropagator};

use super::pipeline::enabled;

pub(super) fn propagator() -> TextMapCompositePropagator {
    TextMapCompositePropagator::new(vec![
        Box::new(TraceContextPropagator::new()),
        Box::new(BaggagePropagator::new()),
    ])
}

static PROPAGATOR: LazyLock<TextMapCompositePropagator> = LazyLock::new(propagator);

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
