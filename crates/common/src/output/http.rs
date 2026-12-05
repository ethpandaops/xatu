use std::{
    io::Write,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use xatu_proto::xatu::DecoratedEvent;

use opentelemetry::Context;

use super::{BatchSink, Headers, opts};
use crate::{
    filter::EventFilterConfig,
    observability::{self, ExportSpan},
    processor::{ItemExporter, ShippingMethod},
};

pub const SINK_TYPE: &str = "http";

#[derive(Debug, Clone, Copy, Deserialize, Serialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Compression {
    #[default]
    None,
    Gzip,
    Zstd,
    Zlib,
    Snappy,
}

pub(crate) fn gzip(data: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(data)?;
    encoder.finish()
}

impl Compression {
    pub fn compress(self, body: Vec<u8>) -> Result<Vec<u8>> {
        Ok(match self {
            Compression::None => body,
            Compression::Gzip => gzip(&body)?,
            Compression::Zlib => {
                let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                e.write_all(&body)?;
                e.finish()?
            }
            Compression::Zstd => zstd::encode_all(&body[..], 3)?,
            Compression::Snappy => snap::raw::Encoder::new().compress_vec(&body)?,
        })
    }

    pub fn content_encoding(self) -> Option<&'static str> {
        match self {
            Compression::None => None,
            Compression::Gzip => Some("gzip"),
            Compression::Zstd => Some("zstd"),
            Compression::Zlib => Some("deflate"),
            Compression::Snappy => Some("snappy"),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub address: String,
    pub headers: Headers,
    pub max_queue_size: usize,
    #[serde(with = "crate::duration")]
    pub batch_timeout: Duration,
    #[serde(with = "crate::duration")]
    pub export_timeout: Duration,
    pub max_export_batch_size: usize,
    pub compression: Compression,
    pub keep_alive: Option<bool>,
    pub workers: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            address: String::new(),
            headers: Headers::new(),
            max_queue_size: 51200,
            batch_timeout: Duration::from_secs(5),
            export_timeout: Duration::from_secs(30),
            max_export_batch_size: 512,
            compression: Compression::None,
            keep_alive: Some(true),
            workers: 1,
        }
    }
}

struct Exporter {
    config: Config,
    url: Option<reqwest::Url>,
    client: reqwest::Client,
    event_bytes: AtomicUsize,
}

impl Exporter {
    async fn export_group(&self, items: &[Arc<DecoratedEvent>], propagation: Option<&Context>) -> Result<()> {
        let span = ExportSpan::start("HTTPItemExporter.ExportItems", items.len());
        let res = span.active(self.send(items, propagation)).await;
        span.record(&res);
        res
    }

    async fn send(&self, items: &[Arc<DecoratedEvent>], propagation: Option<&Context>) -> Result<()> {
        let compression = self.config.compression;
        let events = items.to_vec();
        let per_event = self.event_bytes.load(Ordering::Relaxed).max(512);
        let (body, event_bytes) =
            tokio::task::spawn_blocking(crate::logging::in_task_context_blocking(move || {
                let mut body = Vec::with_capacity(events.len() * (per_event + per_event / 8));
                for e in &events {
                    serde_json::to_writer(&mut body, &**e)?;
                    body.push(b'\n');
                }
                let event_bytes = body.len().div_ceil(events.len().max(1));
                compression.compress(body).map(|body| (body, event_bytes))
            }))
            .await??;
        self.event_bytes.store(event_bytes, Ordering::Relaxed);
        let mut req = self.client.post(&self.config.address);
        for (k, v) in &self.config.headers {
            req = req.header(k, v);
        }
        req = req.header("Content-Type", "application/x-ndjson");
        if let Some(enc) = self.config.compression.content_encoding() {
            req = req.header("Content-Encoding", enc);
        }
        let client_span = self
            .url
            .as_ref()
            .and_then(|url| observability::http_client_context(propagation, url));
        if let Some(cx) = &client_span {
            for (k, v) in observability::injected(cx) {
                req = req.header(k, v);
            }
        }
        let rsp = match req.body(body).send().await {
            Ok(rsp) => rsp,
            Err(e) => {
                let e = e.without_url();
                observability::http_client_response(client_span.as_ref(), Err(&e));
                return Err(e.into());
            }
        };
        observability::http_client_response(
            client_span.as_ref(),
            Ok((rsp.status().as_u16(), protocol_version(rsp.version()))),
        );
        if rsp.status() != reqwest::StatusCode::OK {
            bail!("status code: {}", rsp.status().as_u16());
        }
        rsp.bytes().await?;
        Ok(())
    }
}

fn protocol_version(v: reqwest::Version) -> &'static str {
    match v {
        reqwest::Version::HTTP_09 => "0.9",
        reqwest::Version::HTTP_10 => "1.0",
        reqwest::Version::HTTP_2 => "2",
        reqwest::Version::HTTP_3 => "3",
        _ => "1.1",
    }
}

#[async_trait]
impl ItemExporter<DecoratedEvent> for Exporter {
    async fn export_items(&self, items: &[Arc<DecoratedEvent>]) -> Result<()> {
        self.export_group(items, None).await
    }

    async fn export_traceable_items(
        &self,
        items: &[Arc<DecoratedEvent>],
        contexts: &[Context],
    ) -> Result<()> {
        if contexts.is_empty() {
            return self.export_group(items, None).await;
        }
        let mut errors = Vec::new();
        for (cx, group) in observability::group_by_propagation(items, contexts) {
            if let Err(e) = self.export_group(&group, Some(&cx)).await {
                errors.push(e);
            }
        }
        observability::join_errors(&errors)
    }
}

pub fn new(
    name: &str,
    config: Config,
    filter: &EventFilterConfig,
    shipping: ShippingMethod,
) -> Result<BatchSink> {
    if config.address.is_empty() {
        bail!("address is required");
    }
    let mut builder = reqwest::Client::builder().timeout(config.export_timeout);
    if config.keep_alive == Some(false) {
        tracing::warn!(keep_alive = false, "Disabling keep-alives");
        builder = builder.pool_max_idle_per_host(0);
    }
    let o = opts(
        config.max_queue_size,
        config.batch_timeout,
        config.export_timeout,
        config.max_export_batch_size,
        config.workers,
        shipping,
    );
    let exporter = Exporter {
        client: builder.build()?,
        url: reqwest::Url::parse(&config.address).ok(),
        event_bytes: AtomicUsize::new(0),
        config,
    };
    BatchSink::new(name, SINK_TYPE, filter, Arc::new(exporter), o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::Sink;

    async fn serve(reply: &'static [u8]) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0u8; 4096]).await;
                let _ = stream.write_all(reply).await;
            }
        });
        port
    }

    #[tokio::test]
    async fn export_errors_leave_out_the_address() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = closed.local_addr().unwrap().port();
        drop(closed);
        let truncated = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{").await;
        for port in [refused, truncated] {
            let config = Config {
                address: format!("http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET?key=QUERYSECRET"),
                ..Config::default()
            };
            let sink = new(
                "http",
                config,
                &EventFilterConfig::default(),
                ShippingMethod::Sync,
            )
            .unwrap();
            sink.start().await.unwrap();
            let err = sink
                .handle_new_decorated_event(Arc::new(DecoratedEvent::default()))
                .await
                .unwrap_err();
            let err = format!("{err:#}");
            for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
                assert!(!err.contains(secret), "{secret} in {err}");
            }
            sink.stop().await.unwrap();
        }
    }
}
