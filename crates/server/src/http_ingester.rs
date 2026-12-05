use std::{io::Read, net::SocketAddr, sync::Arc};

use anyhow::{Result, anyhow, bail};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, Method, StatusCode, header, request::Parts},
    response::{IntoResponse, Response},
    routing::any,
};
use http_body_util::{BodyExt, LengthLimitError, Limited};
use prost::Message;
use prost_reflect::{DeserializeOptions, DynamicMessage};
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::{CreateEventsRequest, CreateEventsResponse, DecoratedEvent};

use crate::{
    ingest::{Origin, Pipeline},
    redact::message_descriptor,
};

const MODULE: &str = "http-ingester";

#[derive(Debug, Clone, Copy)]
struct BodyLimits {
    wire: usize,
    decoded: usize,
}

const BODY_LIMITS: BodyLimits = BodyLimits {
    wire: crate::MAX_RECV_MSG_SIZE,
    decoded: crate::MAX_RECV_MSG_SIZE,
};

struct Ingester {
    pipeline: Arc<Pipeline>,
    limits: BodyLimits,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub addr: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            addr: ":8087".into(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.enabled && self.addr.is_empty() {
            bail!("addr is required when HTTP ingester is enabled");
        }
        Ok(())
    }
}

fn text_error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        format!("{msg}\n"),
    )
        .into_response()
}

fn too_large() -> Response {
    text_error(StatusCode::PAYLOAD_TOO_LARGE, "request body too large")
}

enum InflateError {
    TooLarge,
    Corrupt,
}

fn inflate(body: &[u8], limit: usize) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(body)
        .take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| InflateError::Corrupt)?;
    if out.len() > limit {
        return Err(InflateError::TooLarge);
    }
    Ok(out)
}

async fn read_body(
    headers: &HeaderMap,
    body: Body,
    limits: BodyLimits,
    gzip: bool,
) -> Result<Bytes, Response> {
    let declared = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|n| n > limits.wire as u64) {
        return Err(too_large());
    }
    let wire = match Limited::new(body, limits.wire).collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(e) if e.is::<LengthLimitError>() => return Err(too_large()),
        Err(_) => return Err(text_error(StatusCode::BAD_REQUEST, "failed to read request body")),
    };
    if !gzip {
        return if wire.len() > limits.decoded {
            Err(too_large())
        } else {
            Ok(wire)
        };
    }
    match tokio::task::spawn_blocking(xatu_common::logging::in_task_context_blocking(move || {
        inflate(&wire, limits.decoded)
    }))
    .await
    {
        Ok(Ok(decoded)) => Ok(decoded.into()),
        Ok(Err(InflateError::TooLarge)) => Err(too_large()),
        Ok(Err(InflateError::Corrupt)) => Err(text_error(
            StatusCode::BAD_REQUEST,
            "failed to decompress gzip body",
        )),
        Err(_) => Err(text_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "failed to decompress gzip body",
        )),
    }
}

fn parse_json_request(value: serde_json::Value) -> Result<CreateEventsRequest> {
    let desc = message_descriptor("xatu.CreateEventsRequest")?;
    let opts = DeserializeOptions::new().deny_unknown_fields(false);
    let msg = DynamicMessage::deserialize_with_options(desc, value, &opts)?;
    Ok(msg.transcode_to()?)
}

/// Parses a protojson body, accepting Vector's batched `[{"events":[...]}, ...]` arrays.
pub fn parse_json_body(body: &[u8]) -> Result<Vec<DecoratedEvent>> {
    let trimmed = body.trim_ascii();
    if trimmed.first() == Some(&b'[') {
        let requests: Vec<serde_json::Value> =
            serde_json::from_slice(trimmed).map_err(|e| anyhow!("failed to parse JSON array: {e}"))?;
        let mut events = Vec::new();
        for (idx, raw) in requests.into_iter().enumerate() {
            let req = parse_json_request(raw)
                .map_err(|e| anyhow!("failed to parse request at index {idx}: {e}"))?;
            events.extend(req.events);
        }
        return Ok(events);
    }
    let value: serde_json::Value = serde_json::from_slice(body)?;
    Ok(parse_json_request(value)?.events)
}

fn client_ip(headers: &HeaderMap, remote: SocketAddr) -> String {
    let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or_default();
    let real = get("x-real-ip");
    if !real.is_empty() {
        return real.trim().to_string();
    }
    let fwd = get("x-forwarded-for");
    if !fwd.is_empty() {
        return fwd.split(',').next().unwrap_or_default().trim().to_string();
    }
    remote.ip().to_canonical().to_string()
}

async fn handle(
    State(ingester): State<Arc<Ingester>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let pipeline = &ingester.pipeline;
    let (Parts { method, headers, .. }, body) = request.into_parts();
    if method != Method::POST {
        return text_error(StatusCode::METHOD_NOT_ALLOWED, "method not allowed");
    }
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty());
    let Ok(identity) = pipeline.authenticate(auth) else {
        return text_error(StatusCode::UNAUTHORIZED, "unauthorized");
    };
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if content_type != "application/x-protobuf" && content_type != "application/json" {
        return text_error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported content type, expected application/x-protobuf or application/json",
        );
    }
    let gzip = headers
        .get(header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        == Some("gzip");
    let body = match read_body(&headers, body, ingester.limits, gzip).await {
        Ok(body) => body,
        Err(response) => return response,
    };
    let parsed = if content_type == "application/json" {
        parse_json_body(&body)
    } else {
        CreateEventsRequest::decode(body.as_ref())
            .map(|r| r.events)
            .map_err(Into::into)
    };
    let events = match parsed {
        Ok(e) => e,
        Err(e) => {
            tracing::error!(
                "server/module" = MODULE,
                error = %e,
                body_length = body.len(),
                content_type,
                "Failed to unmarshal request"
            );
            return text_error(StatusCode::BAD_REQUEST, &format!("failed to parse request: {e}"));
        }
    };
    let input = events.len();
    if input > 0 {
        let types: Vec<String> = events
            .iter()
            .filter_map(|e| e.event.as_ref())
            .map(|e| crate::events::event_name(e).into_owned())
            .collect();
        tracing::debug!(
            "server/module" = MODULE,
            events_count = input,
            event_types = %serde_json::to_string(&types).unwrap_or_default(),
            "Received events via HTTP"
        );
    }
    let ip = client_ip(&headers, remote);
    let origin = Origin {
        real_ip: Some(ip.clone()),
        forwarded_for: Some(ip.clone()),
        peer: ip.parse().ok(),
    };
    match pipeline
        .process_and_send(MODULE, events, identity.as_ref(), &origin)
        .await
    {
        Ok(count) => {
            tracing::debug!(
                "server/module" = MODULE,
                filtered_events_count = count,
                input_events_count = input,
                "Events processed by handler"
            );
            let resp = CreateEventsResponse {
                events_ingested: Some(pbjson_types::UInt64Value { value: count }),
            };
            (
                StatusCode::ACCEPTED,
                [(header::CONTENT_TYPE, "application/x-protobuf")],
                resp.encode_to_vec(),
            )
                .into_response()
        }
        Err(e) => {
            tracing::error!("server/module" = MODULE, error = %e, events_count = input, "Failed to process events");
            text_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("failed to process events: {e}"),
            )
        }
    }
}

/// Serves `/v1/events`. Bodies over the gRPC receive limit, on the wire or after gzip
/// decompression, are rejected with 413.
pub fn router(pipeline: Arc<Pipeline>) -> Router {
    router_with_limits(pipeline, BODY_LIMITS)
}

fn router_with_limits(pipeline: Arc<Pipeline>, limits: BodyLimits) -> Router {
    Router::new()
        .route("/v1/events", any(handle))
        .fallback(|| async { text_error(StatusCode::NOT_FOUND, "404 page not found") })
        .with_state(Arc::new(Ingester { pipeline, limits }))
}

#[cfg(test)]
mod tests {
    use std::{
        io::Write,
        sync::atomic::{AtomicBool, AtomicI64, Ordering},
        time::Duration,
    };

    use base64::Engine;
    use tower::ServiceExt;

    use super::*;
    use crate::{ingest, store};

    const EVENT_JSON: &[u8] = br#"{"events":[{"event":{"name":"EXECUTION_BLOCK_METRICS","date_time":"2024-01-01T00:00:00Z"},"meta":{"client":{"name":"a"}},"EXECUTION_BLOCK_METRICS":{"source":"client-logs","block_number":"1"}}]}"#;
    const WIDE: BodyLimits = BodyLimits {
        wire: 1 << 20,
        decoded: 1 << 20,
    };

    async fn app(limits: BodyLimits) -> Router {
        let config: ingest::Config = serde_yaml::from_str(
            "authorization:\n  enabled: true\n  groups:\n    g:\n      users:\n        alice:\n          password: pw\nclientNameSalt: salt\n",
        )
        .unwrap();
        let pipeline = Pipeline::new(
            MODULE,
            &config,
            Arc::new(AtomicI64::new(0)),
            None,
            Arc::new(store::Cache::new(&store::Config::default()).unwrap()),
        )
        .unwrap();
        pipeline.start().await.unwrap();
        router_with_limits(Arc::new(pipeline), limits)
    }

    fn protobuf_body() -> Vec<u8> {
        let events = parse_json_body(EVENT_JSON).unwrap();
        CreateEventsRequest { events }.encode_to_vec()
    }

    fn gzip(body: &[u8]) -> Vec<u8> {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(body).unwrap();
        enc.finish().unwrap()
    }

    fn request(password: &str, gzip: bool, body: Body) -> Request {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("alice:{password}"));
        let mut builder = Request::post("/v1/events")
            .header(header::AUTHORIZATION, format!("Basic {token}"))
            .header(header::CONTENT_TYPE, "application/x-protobuf");
        if gzip {
            builder = builder.header(header::CONTENT_ENCODING, "gzip");
        }
        let mut req = builder.body(body).unwrap();
        req.extensions_mut()
            .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 1))));
        req
    }

    async fn send(limits: BodyLimits, gzip: bool, body: Vec<u8>) -> (StatusCode, Option<u64>) {
        let resp = app(limits)
            .await
            .oneshot(request("pw", gzip, Body::from(body)))
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let ingested = (status == StatusCode::ACCEPTED).then(|| {
            CreateEventsResponse::decode(bytes)
                .unwrap()
                .events_ingested
                .unwrap()
                .value
        });
        (status, ingested)
    }

    async fn assert_limits(gzip: bool, body: Vec<u8>, wire: usize, decoded: usize) {
        let wide = WIDE.wire;
        let cases = [
            (wire, decoded, StatusCode::ACCEPTED),
            (wire - 1, wide, StatusCode::PAYLOAD_TOO_LARGE),
            (wide, decoded - 1, StatusCode::PAYLOAD_TOO_LARGE),
        ];
        for (wire, decoded, expected) in cases {
            let limits = BodyLimits { wire, decoded };
            let (status, ingested) = send(limits, gzip, body.clone()).await;
            assert_eq!(status, expected, "{limits:?}");
            assert_eq!(ingested, (expected == StatusCode::ACCEPTED).then_some(1));
        }
    }

    #[tokio::test]
    async fn uncompressed_body_is_bounded_by_both_limits() {
        let body = protobuf_body();
        let len = body.len();
        assert_limits(false, body, len, len).await;
    }

    #[tokio::test]
    async fn gzip_body_is_bounded_on_the_wire_and_after_decompression() {
        let decoded = protobuf_body();
        let body = gzip(&decoded);
        let wire = body.len();
        assert_limits(true, body, wire, decoded.len()).await;
    }

    #[tokio::test]
    async fn gzip_bomb_is_rejected_after_decompression() {
        let body = gzip(&vec![0; 1 << 20]);
        let limits = BodyLimits {
            wire: body.len(),
            decoded: 1024,
        };
        assert_eq!(send(limits, true, body).await.0, StatusCode::PAYLOAD_TOO_LARGE);
    }

    async fn declared_oversized_status(password: &str) -> (StatusCode, bool) {
        let polled = Arc::new(AtomicBool::new(false));
        let flag = polled.clone();
        let stream = futures::stream::poll_fn(move |_| {
            flag.store(true, Ordering::SeqCst);
            std::task::Poll::<Option<Result<Bytes, std::io::Error>>>::Pending
        });
        let mut req = request(password, false, Body::from_stream(stream));
        req.headers_mut()
            .insert(header::CONTENT_LENGTH, (WIDE.wire + 1).into());
        let resp = tokio::time::timeout(Duration::from_secs(5), app(WIDE).await.oneshot(req))
            .await
            .expect("handler waited for a body it should not read")
            .unwrap();
        (resp.status(), polled.load(Ordering::SeqCst))
    }

    #[tokio::test]
    async fn oversized_request_is_rejected_without_reading_the_body() {
        assert_eq!(
            declared_oversized_status("wrong").await,
            (StatusCode::UNAUTHORIZED, false)
        );
        assert_eq!(
            declared_oversized_status("pw").await,
            (StatusCode::PAYLOAD_TOO_LARGE, false)
        );
    }

    #[test]
    fn parses_vector_batched_json_with_unknown_fields() {
        let body = br#"[{"events":[{"event":{"name":"EXECUTION_BLOCK_METRICS","date_time":"2024-01-01T00:00:00Z"},"meta":{"client":{"name":"a"}},"EXECUTION_BLOCK_METRICS":{"source":"client-logs","block_number":"1"},"extra":1}]},{"events":[{"event":{"name":"EXECUTION_BLOCK_METRICS"},"EXECUTION_BLOCK_METRICS":{"block_number":"2"}}]}]"#;
        let events = parse_json_body(body).unwrap();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.data.is_some()));
    }
}
