use std::{net::SocketAddr, sync::LazyLock};

use axum::{Router, routing::get};
use prometheus::{Encoder, Registry, TextEncoder};
use regex::Regex;

pub fn registry() -> &'static Registry {
    prometheus::default_registry()
}

/// The default registry in the Prometheus text format, with `le` and `quantile`
/// label values formatted as Go's client formats them (`1e+06`, not `1000000`).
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

/// Go's `strconv.FormatFloat(v, 'g', -1, 64)`, which is also `fmt`'s `%v`:
/// shortest round-trip digits, in exponent form below 1e-4 and from 1e6, with a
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

/// Registers a collector with the default registry, tolerating a collector
/// that was already registered under the same descriptor.
pub fn register<C: prometheus::core::Collector + Clone + 'static>(collector: C) -> C {
    match prometheus::register(Box::new(collector.clone())) {
        Ok(()) | Err(prometheus::Error::AlreadyReg) => {}
        Err(e) => tracing::warn!(error = %e, "failed to register metric"),
    }
    collector
}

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
    fn floats_format_like_go_strconv() {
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
    fn bucket_and_quantile_labels_match_go() {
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
