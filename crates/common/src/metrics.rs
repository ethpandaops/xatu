use std::{
    any::Any,
    collections::HashMap,
    net::SocketAddr,
    sync::{LazyLock, Mutex, PoisonError},
};

use axum::{Router, routing::get};
use prometheus::{Encoder, Registry, TextEncoder};
use regex::Regex;

pub fn registry() -> &'static Registry {
    prometheus::default_registry()
}

/// The default registry in the Prometheus text format, with `le` and `quantile`
/// label values in exponent form from 1e6 (`1e+06`, not `1000000`), so existing
/// series keep their labels.
pub fn gather_text() -> String {
    let mut buf = Vec::new();
    let encoder = TextEncoder::new();
    let _ = encoder.encode(&prometheus::gather(), &mut buf);
    let text = String::from_utf8(buf).unwrap_or_default();
    let Some(re) = BOUND_LABEL.as_ref() else {
        return text;
    };
    re.replace_all(&text, |c: &regex::Captures<'_>| match c[3].parse::<f64>() {
        Ok(v) => format!("{}{}=\"{}\"", &c[1], &c[2], format_float(v)),
        Err(_) => c[0].to_string(),
    })
    .into_owned()
}

static BOUND_LABEL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r#"([{,])(le|quantile)="([^"]+)""#).ok());

/// Shortest round-trip digits, in exponent form below 1e-4 and from 1e6, with a
/// signed exponent of at least two digits (`1e+06`, `1.5e-07`).
pub fn format_float(v: f64) -> String {
    if v.is_nan() {
        return "NaN".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "+Inf" } else { "-Inf" }.into();
    }
    let sci = format!("{v:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    if (-4..6).contains(&exp) {
        return v.to_string();
    }
    let sign = if exp < 0 { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exp.abs())
}

pub fn router() -> Router {
    Router::new().route("/metrics", get(|| async { gather_text() }))
}

pub async fn serve(addr: &str) -> anyhow::Result<()> {
    let addr = normalize_addr(addr);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(addr = %addr, "Starting metrics server");
    axum::serve(listener, router()).await?;
    Ok(())
}

pub fn spawn(addr: &str) {
    if addr.is_empty() {
        return;
    }
    let addr = addr.to_string();
    tokio::spawn(async move {
        if let Err(e) = serve(&addr).await {
            tracing::error!(error = %e, "metrics server failed");
        }
    });
}

pub fn normalize_addr(addr: &str) -> String {
    if let Some(port) = addr.strip_prefix(':') {
        format!("0.0.0.0:{port}")
    } else {
        addr.to_string()
    }
}

pub fn parse_addr(addr: &str) -> anyhow::Result<SocketAddr> {
    Ok(normalize_addr(addr).parse()?)
}

/// Registers a collector with the default registry. When a collector of the same
/// type and descriptors was registered here before, returns that one instead, so
/// the values recorded through it are the ones served. Any other registration
/// failure, such as the same descriptors registered with another collector type
/// or outside this function, is logged as a warning and `collector` is returned
/// unregistered.
pub fn register<C: prometheus::core::Collector + Clone + 'static>(collector: C) -> C {
    let descriptors: Vec<u64> = collector.desc().iter().map(|d| d.id).collect();
    let mut registered = REGISTERED.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(existing) = registered.get(&descriptors).and_then(|c| c.downcast_ref::<C>()) {
        return existing.clone();
    }
    match prometheus::register(Box::new(collector.clone())) {
        Ok(()) => {
            registered.insert(descriptors, Box::new(collector.clone()));
        }
        Err(e) => tracing::warn!(error = %e, "failed to register metric"),
    }
    collector
}

type Collectors = HashMap<Vec<u64>, Box<dyn Any + Send + Sync>>;

static REGISTERED: LazyLock<Mutex<Collectors>> = LazyLock::new(Mutex::default);

/// Unwraps a metric constructor result. Metric names, help strings and labels
/// are compile-time constants, so construction only fails on a programming error.
#[expect(
    clippy::expect_used,
    reason = "metric definitions are static and validated in tests"
)]
pub fn must<T>(result: prometheus::Result<T>) -> T {
    result.expect("invalid metric definition")
}

pub fn counter_vec(name: &str, help: &str, labels: &[&str]) -> prometheus::CounterVec {
    register(must(prometheus::CounterVec::new(
        prometheus::Opts::new(name, help),
        labels,
    )))
}

pub fn gauge_vec(name: &str, help: &str, labels: &[&str]) -> prometheus::GaugeVec {
    register(must(prometheus::GaugeVec::new(
        prometheus::Opts::new(name, help),
        labels,
    )))
}

pub fn histogram_vec(name: &str, help: &str, buckets: Vec<f64>, labels: &[&str]) -> prometheus::HistogramVec {
    register(must(prometheus::HistogramVec::new(
        prometheus::HistogramOpts::new(name, help).buckets(buckets),
        labels,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_format_with_shortest_digits() {
        let cases = [
            (1_000_000.0, "1e+06"),
            (500_000.0, "500000"),
            (2_500_000.0, "2.5e+06"),
            (1_234_567.0, "1.234567e+06"),
            (0.01, "0.01"),
            (0.0001, "0.0001"),
            (0.00001, "1e-05"),
            (-2.5e-10, "-2.5e-10"),
            (1e21, "1e+21"),
            (100.0, "100"),
            (50_000.000_000_000_01, "50000.00000000001"),
            (f64::INFINITY, "+Inf"),
        ];
        for (v, want) in cases {
            assert_eq!(format_float(v), want);
        }
    }

    #[test]
    fn a_metric_registered_again_records_into_the_served_collector() {
        let first = counter_vec("xatu_test_reregistered_total", "test", &["service"]);
        first.with_label_values(&["a"]).inc();
        let again = counter_vec("xatu_test_reregistered_total", "test", &["service"]);
        again.with_label_values(&["a"]).inc();

        assert!(gather_text().contains("xatu_test_reregistered_total{service=\"a\"} 2\n"));
    }

    #[test]
    fn bucket_and_quantile_labels_use_exponent_form() {
        let h = histogram_vec(
            "xatu_test_bounds_seconds",
            "test",
            vec![0.5, 1_000_000.0],
            &["handle"],
        );
        h.with_label_values(&["le=\"2000000\""]).observe(1.0);
        let text = gather_text();
        let lines: Vec<&str> = text
            .lines()
            .filter(|l| l.starts_with("xatu_test_bounds_seconds_bucket"))
            .collect();
        assert_eq!(
            lines,
            vec![
                r#"xatu_test_bounds_seconds_bucket{handle="le=\"2000000\"",le="0.5"} 0"#,
                r#"xatu_test_bounds_seconds_bucket{handle="le=\"2000000\"",le="1e+06"} 1"#,
                r#"xatu_test_bounds_seconds_bucket{handle="le=\"2000000\"",le="+Inf"} 1"#,
            ]
        );
    }
}
