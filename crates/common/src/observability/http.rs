use opentelemetry::{
    Context, KeyValue,
    context::FutureExt,
    trace::{SpanKind, Status, TraceContextExt, Tracer},
};

use super::{
    pipeline::{HTTP_TRACER, enabled},
    propagation::extract_http,
};

/// Tracing middleware for an axum router (`Router::layer(axum::middleware::from_fn(..))`):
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
    result: Result<(u16, &'static str), &reqwest::Error>,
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
            let error_type = if e.is_timeout() {
                "timeout"
            } else if e.is_connect() {
                "connect"
            } else {
                "_OTHER"
            };
            span.set_attribute(KeyValue::new("error.type", error_type));
            span.set_status(Status::error(e.to_string()));
        }
    }
}
