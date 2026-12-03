use std::{io::Read, net::SocketAddr, sync::Arc};

use anyhow::{Result, anyhow, bail};
use axum::{
    Router,
    body::Bytes,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use prost::Message;
use prost_reflect::{DeserializeOptions, DynamicMessage};
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::{CreateEventsRequest, CreateEventsResponse, DecoratedEvent};

use crate::{
    ingest::{Origin, Pipeline},
    redact::message_descriptor,
};

const MODULE: &str = "http-ingester";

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
    State(pipeline): State<Arc<Pipeline>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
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
    let body: Vec<u8> = if gzip {
        let mut out = Vec::new();
        if flate2::read::MultiGzDecoder::new(body.as_ref())
            .read_to_end(&mut out)
            .is_err()
        {
            return text_error(StatusCode::BAD_REQUEST, "failed to decompress gzip body");
        }
        out
    } else {
        body.to_vec()
    };
    let parsed = if content_type == "application/json" {
        parse_json_body(&body)
    } else {
        CreateEventsRequest::decode(body.as_slice())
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
        .process_and_send(events, identity.as_ref(), &origin)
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

pub fn router(pipeline: Arc<Pipeline>) -> Router {
    Router::new()
        .route("/v1/events", any(handle))
        .fallback(|| async { text_error(StatusCode::NOT_FOUND, "404 page not found") })
        .layer(DefaultBodyLimit::disable())
        .with_state(pipeline)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vector_batched_json_with_unknown_fields() {
        let body = br#"[{"events":[{"event":{"name":"EXECUTION_BLOCK_METRICS","date_time":"2024-01-01T00:00:00Z"},"meta":{"client":{"name":"a"}},"EXECUTION_BLOCK_METRICS":{"source":"client-logs","block_number":"1"},"extra":1}]},{"events":[{"event":{"name":"EXECUTION_BLOCK_METRICS"},"EXECUTION_BLOCK_METRICS":{"block_number":"2"}}]}]"#;
        let events = parse_json_body(body).unwrap();
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|e| e.data.is_some()));
    }
}
