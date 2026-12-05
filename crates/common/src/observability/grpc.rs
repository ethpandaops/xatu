use http_body_util::BodyExt as _;
use opentelemetry::{
    Context, KeyValue,
    context::FutureExt,
    trace::{SpanKind, Status, TraceContextExt, Tracer},
};

use super::{
    pipeline::{GRPC_TRACER, enabled},
    propagation::extract_http,
};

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
