use std::{io::Read, sync::Arc};

use axum::{
    Router,
    body::{Body, Bytes},
    http::{HeaderMap, Method, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use futures::future::BoxFuture;
use http_body_util::BodyExt;
use opentelemetry_proto::tonic::collector::{
    logs::v1::ExportLogsServiceRequest, metrics::v1::ExportMetricsServiceRequest,
};
use tokio_util::sync::CancellationToken;

use super::{Inner, LOGS_PATH, MAX_REQUEST_BYTES, METRICS_PATH, detached};

const PROTOBUF_MEDIA_TYPE: &str = "application/x-protobuf";

/// `google.rpc.Status`, the OTLP/HTTP error body.
#[derive(Clone, PartialEq, prost::Message)]
struct RpcStatus {
    #[prost(int32, tag = "1")]
    code: i32,
    #[prost(string, tag = "2")]
    message: String,
}

pub(super) fn router(inner: Arc<Inner>) -> Router {
    let logs = inner.clone();
    Router::new()
        .route(
            LOGS_PATH,
            any(move |method: Method, headers: HeaderMap, body: Body| {
                serve::<ExportLogsServiceRequest, _>(
                    method,
                    headers,
                    body,
                    "ExportLogsServiceRequest",
                    move |req, cancel| Box::pin(async move { logs.export_logs(&req, &cancel).await }),
                )
            }),
        )
        .route(
            METRICS_PATH,
            any(move |method: Method, headers: HeaderMap, body: Body| {
                serve::<ExportMetricsServiceRequest, _>(
                    method,
                    headers,
                    body,
                    "ExportMetricsServiceRequest",
                    move |req, cancel| Box::pin(async move { inner.export_metrics(&req, &cancel).await }),
                )
            }),
        )
        .fallback(|| async {
            (
                StatusCode::NOT_FOUND,
                [
                    (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                    (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                ],
                "404 page not found\n",
            )
        })
}

async fn serve<Req, Resp>(
    method: Method,
    headers: HeaderMap,
    body: Body,
    name: &str,
    export: impl FnOnce(Req, CancellationToken) -> BoxFuture<'static, Result<Resp, String>> + Send + 'static,
) -> Response
where
    Req: prost::Message + Default + Send + 'static,
    Resp: prost::Message + Send + 'static,
{
    if method != Method::POST {
        return status(
            StatusCode::METHOD_NOT_ALLOWED,
            tonic::Code::Unimplemented,
            "only POST is supported",
        );
    }
    let content_type = headers.get(header::CONTENT_TYPE).map_or_else(String::new, |v| {
        String::from_utf8_lossy(v.as_bytes()).into_owned()
    });
    if media_type(&content_type).as_deref() != Some(PROTOBUF_MEDIA_TYPE) {
        return status(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            tonic::Code::InvalidArgument,
            &format!("only {PROTOBUF_MEDIA_TYPE} is supported"),
        );
    }
    let encoding = headers
        .get(header::CONTENT_ENCODING)
        .map_or_else(String::new, |v| {
            String::from_utf8_lossy(v.as_bytes()).into_owned()
        });
    let body = match read_body(body, &encoding).await {
        Ok(body) => body,
        Err(e) => return status(StatusCode::BAD_REQUEST, tonic::Code::InvalidArgument, &e),
    };
    let Ok(req) = Req::decode(body.as_slice()) else {
        return status(
            StatusCode::BAD_REQUEST,
            tonic::Code::InvalidArgument,
            &format!("invalid {name}"),
        );
    };
    match detached(move |cancel| export(req, cancel)).await {
        Ok(resp) => (
            [(header::CONTENT_TYPE, PROTOBUF_MEDIA_TYPE)],
            Bytes::from(resp.encode_to_vec()),
        )
            .into_response(),
        Err(e) => status(StatusCode::SERVICE_UNAVAILABLE, tonic::Code::Unavailable, &e),
    }
}

fn status(http: StatusCode, code: tonic::Code, message: &str) -> Response {
    let body = RpcStatus {
        code: code as i32,
        message: message.to_string(),
    };
    (
        http,
        [(header::CONTENT_TYPE, PROTOBUF_MEDIA_TYPE)],
        Bytes::from(prost::Message::encode_to_vec(&body)),
    )
        .into_response()
}

const TSPECIALS: &str = "()<>@,;:\\\"/[]?=";

fn is_token_char(c: char) -> bool {
    c > ' ' && c < '\u{7f}' && !TSPECIALS.contains(c)
}

fn consume_token(v: &str) -> (&str, &str) {
    match v.find(|c| !is_token_char(c)) {
        None => (v, ""),
        Some(i) => (&v[..i], &v[i..]),
    }
}

fn consume_value(v: &str) -> (String, &str) {
    let Some(quoted) = v.strip_prefix('"') else {
        let (token, rest) = consume_token(v);
        return (token.to_string(), rest);
    };
    let bytes = quoted.as_bytes();
    let mut value = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return (String::from_utf8_lossy(&value).into_owned(), &quoted[i + 1..]),
            b'\\' if i + 1 < bytes.len() && TSPECIALS.as_bytes().contains(&bytes[i + 1]) => {
                value.push(bytes[i + 1]);
                i += 1;
            }
            b'\r' | b'\n' => return (String::new(), v),
            b => value.push(b),
        }
        i += 1;
    }
    (String::new(), v)
}

fn consume_media_param(v: &str) -> Option<(String, String, &str)> {
    let rest = v.trim_start().strip_prefix(';')?.trim_start();
    let (param, rest) = consume_token(rest);
    if param.is_empty() {
        return None;
    }
    let rest = rest.trim_start().strip_prefix('=')?.trim_start();
    let (value, after) = consume_value(rest);
    if value.is_empty() && after.len() == rest.len() {
        return None;
    }
    Some((param.to_lowercase(), value, after))
}

/// The media type of a Content-Type value, or `None` where Go's
/// `mime.ParseMediaType` fails.
fn media_type(v: &str) -> Option<String> {
    let base = v.split(';').next().unwrap_or_default();
    let media_type = base.to_lowercase().trim().to_string();
    let (typ, rest) = consume_token(&media_type);
    if typ.is_empty() {
        return None;
    }
    if !rest.is_empty() {
        let (subtype, rest) = consume_token(rest.strip_prefix('/')?);
        if subtype.is_empty() || !rest.is_empty() {
            return None;
        }
    }
    let mut params = std::collections::HashMap::new();
    let mut v = &v[base.len()..];
    while !v.is_empty() {
        v = v.trim_start();
        if v.is_empty() {
            break;
        }
        let Some((key, value, rest)) = consume_media_param(v) else {
            if v.trim() == ";" {
                break;
            }
            return None;
        };
        if params.get(&key).is_some_and(|existing| *existing != value) {
            return None;
        }
        params.insert(key, value);
        v = rest;
    }
    Some(media_type)
}

async fn read_body(body: Body, encoding: &str) -> Result<Vec<u8>, String> {
    let mut raw = Vec::new();
    let mut body = body;
    let mut too_large = false;
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| format!("failed to read body: {e}"))?;
        if let Some(data) = frame.data_ref() {
            if raw.len() + data.len() > MAX_REQUEST_BYTES {
                raw.extend_from_slice(&data[..MAX_REQUEST_BYTES - raw.len()]);
                too_large = true;
                break;
            }
            raw.extend_from_slice(data);
        }
    }
    let body = match encoding {
        "" | "identity" => {
            if too_large {
                return Err("failed to read body: http: request body too large".into());
            }
            raw
        }
        "gzip" => gunzip(&raw, too_large)?,
        other => {
            return Err(format!(
                "unsupported content encoding {}",
                super::decode::quote(other)
            ));
        }
    };
    if body.len() > MAX_REQUEST_BYTES {
        return Err("request body is too large".into());
    }
    Ok(body)
}

const UNEXPECTED_EOF: &str = "unexpected EOF";

/// Why reading a gzip member failed, as Go's `compress/gzip` reports it.
enum GzipError {
    Eof,
    Other(String),
}

/// Reads a gzip member header like Go's `gzip.Reader`, returning the offset of
/// the deflate stream. `truncated` is the error reported when `raw` ends early.
fn gzip_header(raw: &[u8], truncated: &str) -> Result<usize, GzipError> {
    const HEADER: &str = "gzip: invalid header";
    let short = |n: usize| {
        if n == 0 {
            GzipError::Eof
        } else {
            GzipError::Other(truncated.to_string())
        }
    };
    if raw.len() < 10 {
        return Err(short(raw.len()));
    }
    if raw[0] != 0x1f || raw[1] != 0x8b || raw[2] != 8 {
        return Err(GzipError::Other(HEADER.into()));
    }
    let flags = raw[3];
    let mut pos = 10;
    let need = |pos: usize, n: usize| {
        if raw.len() < pos + n {
            Err(GzipError::Other(truncated.to_string()))
        } else {
            Ok(())
        }
    };
    if flags & 0x04 != 0 {
        need(pos, 2)?;
        let len = usize::from(u16::from_le_bytes([raw[pos], raw[pos + 1]]));
        pos += 2;
        need(pos, len)?;
        pos += len;
    }
    for flag in [0x08, 0x10] {
        if flags & flag != 0 {
            let Some(end) = raw[pos..].iter().take(512).position(|&b| b == 0) else {
                return Err(GzipError::Other(if raw.len() - pos >= 512 {
                    HEADER.into()
                } else {
                    truncated.to_string()
                }));
            };
            pos += end + 1;
        }
    }
    if flags & 0x02 != 0 {
        need(pos, 2)?;
        let digest = u16::from_le_bytes([raw[pos], raw[pos + 1]]);
        let mut crc = flate2::Crc::new();
        crc.update(&raw[..pos]);
        if digest != crc.sum() as u16 {
            return Err(GzipError::Other(HEADER.into()));
        }
        pos += 2;
    }
    Ok(pos)
}

/// Decompresses a gzip body as Go's `gzip.Reader` behind a 16 MiB
/// `http.MaxBytesReader` and an `io.LimitReader` of 16 MiB + 1 bytes would.
/// `too_large` marks a raw body cut at the limit.
fn gunzip(raw: &[u8], too_large: bool) -> Result<Vec<u8>, String> {
    let truncated = if too_large {
        "http: request body too large"
    } else {
        UNEXPECTED_EOF
    };
    let mut pos = match gzip_header(raw, truncated) {
        Ok(pos) => pos,
        Err(GzipError::Eof) => {
            return Err(format!(
                "invalid gzip body: {}",
                if too_large { truncated } else { "EOF" }
            ));
        }
        Err(GzipError::Other(e)) => return Err(format!("invalid gzip body: {e}")),
    };
    let limit = MAX_REQUEST_BYTES + 1;
    let mut out = Vec::new();
    loop {
        let mut inflate = flate2::bufread::DeflateDecoder::new(&raw[pos..]);
        let start = out.len();
        let read = (&mut inflate).take((limit - start) as u64).read_to_end(&mut out);
        if out.len() >= limit {
            return Ok(out);
        }
        if let Err(e) = read {
            let message = if e.kind() == std::io::ErrorKind::UnexpectedEof {
                truncated.to_string()
            } else {
                format!("flate: corrupt input before offset {}", inflate.total_in())
            };
            return Err(format!("failed to read body: {message}"));
        }
        pos += usize::try_from(inflate.total_in()).unwrap_or(raw.len());
        if raw.len() < pos + 8 {
            return Err(format!("failed to read body: {truncated}"));
        }
        let crc = u32::from_le_bytes([raw[pos], raw[pos + 1], raw[pos + 2], raw[pos + 3]]);
        let size = u32::from_le_bytes([raw[pos + 4], raw[pos + 5], raw[pos + 6], raw[pos + 7]]);
        let mut digest = flate2::Crc::new();
        digest.update(&out[start..]);
        if digest.sum() != crc || (out.len() - start) as u32 != size {
            return Err("failed to read body: gzip: invalid checksum".into());
        }
        pos += 8;
        match gzip_header(&raw[pos..], truncated) {
            Ok(n) => pos += n,
            Err(GzipError::Eof) if too_large => return Err(format!("failed to read body: {truncated}")),
            Err(GzipError::Eof) => return Ok(out),
            Err(GzipError::Other(e)) => return Err(format!("failed to read body: {e}")),
        }
    }
}
