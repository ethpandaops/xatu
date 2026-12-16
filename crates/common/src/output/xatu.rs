use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use anyhow::{Result, bail};
use async_trait::async_trait;
use opentelemetry::Context;
use prometheus::CounterVec;
use prost::{
    Message,
    bytes::{Buf, BufMut},
    encoding::{self, DecodeContext, WireType},
};
use serde::{Deserialize, Serialize};
use tonic::codegen::http::uri::PathAndQuery;
use tonic::{
    Code, Request, Status,
    codec::CompressionEncoding,
    metadata::{AsciiMetadataKey, AsciiMetadataValue, MetadataKey},
    transport::{Channel, ClientTlsConfig, Endpoint},
};
use xatu_proto::xatu::{
    ClientMeta, CreateEventsResponse, Meta, client_meta::AdditionalData,
    coordinator_client::CoordinatorClient, decorated_event::Data,
};

use super::{BatchSink, Headers, Queued, opts};
use crate::{
    filter::EventFilterConfig,
    metrics,
    observability::{self, ExportSpan},
    processor::{ItemExporter, ShippingMethod},
};

pub const SINK_TYPE: &str = "xatu";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RetryConfig {
    pub enabled: bool,
    #[serde(with = "crate::duration")]
    pub scalar: Duration,
    pub max_attempts: u32,
}

impl Default for RetryConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            scalar: Duration::from_millis(500),
            max_attempts: 3,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeepAliveConfig {
    pub enabled: Option<bool>,
    #[serde(with = "crate::duration")]
    pub time: Duration,
    #[serde(with = "crate::duration")]
    pub timeout: Duration,
}

impl Default for KeepAliveConfig {
    fn default() -> Self {
        Self {
            enabled: Some(true),
            time: Duration::from_secs(150),
            timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub address: String,
    pub headers: Headers,
    pub tls: bool,
    pub max_queue_size: usize,
    #[serde(with = "crate::duration")]
    pub batch_timeout: Duration,
    #[serde(with = "crate::duration")]
    pub export_timeout: Duration,
    pub max_export_batch_size: usize,
    pub workers: usize,
    pub retry: RetryConfig,
    pub keep_alive: KeepAliveConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            address: String::new(),
            headers: Headers::new(),
            tls: false,
            max_queue_size: 51200,
            batch_timeout: Duration::from_secs(5),
            export_timeout: Duration::from_secs(30),
            max_export_batch_size: 512,
            workers: 1,
            retry: RetryConfig::default(),
            keep_alive: KeepAliveConfig::default(),
        }
    }
}

pub fn endpoint(address: &str, tls: bool, keep_alive: &KeepAliveConfig) -> Result<Endpoint> {
    let scheme = if tls { "https" } else { "http" };
    let mut ep = Endpoint::from_shared(format!("{scheme}://{address}"))?;
    if tls {
        ep = ep.tls_config(ClientTlsConfig::new().with_native_roots())?;
    }
    if keep_alive.enabled == Some(true) {
        ep = ep
            .http2_keep_alive_interval(keep_alive.time)
            .keep_alive_timeout(keep_alive.timeout)
            .keep_alive_while_idle(true);
    }
    Ok(ep)
}

/// gRPC request metadata.
pub type Metadata = Vec<(AsciiMetadataKey, AsciiMetadataValue)>;

/// `headers` as gRPC request metadata, with the names lowercased.
pub fn metadata(headers: &Headers) -> Result<Metadata> {
    let mut metadata = Vec::new();
    for (k, v) in headers {
        metadata.push((MetadataKey::from_bytes(k.to_lowercase().as_bytes())?, v.parse()?));
    }
    Ok(metadata)
}

/// A client of the xatu coordinator at `address`: gzip in both directions, no
/// keepalive, connecting on first use, and sending `headers` with every
/// request built by [`CoordinatorRpc::request`].
#[derive(Clone)]
pub struct CoordinatorRpc {
    pub client: CoordinatorClient<Channel>,
    headers: Arc<Metadata>,
}

impl CoordinatorRpc {
    pub fn new(address: &str, tls: bool, headers: &Headers) -> Result<Self> {
        let keep_alive = KeepAliveConfig {
            enabled: Some(false),
            ..KeepAliveConfig::default()
        };
        let client = CoordinatorClient::new(endpoint(address, tls, &keep_alive)?.connect_lazy())
            .send_compressed(CompressionEncoding::Gzip)
            .accept_compressed(CompressionEncoding::Gzip);
        Ok(Self {
            client,
            headers: Arc::new(metadata(headers)?),
        })
    }

    pub fn request<T>(&self, msg: T) -> Request<T> {
        let mut req = Request::new(msg);
        for (k, v) in self.headers.iter() {
            req.metadata_mut().insert(k.clone(), v.clone());
        }
        req
    }
}

struct Exporter {
    config: Config,
    headers: Metadata,
    channel: Channel,
    peer: tokio::sync::OnceCell<Option<(String, u16)>>,
}

const GRPC_SERVICE: &str = "xatu.EventIngester";
const GRPC_METHOD: &str = "CreateEvents";
const GRPC_FULL_METHOD: &str = "xatu.EventIngester/CreateEvents";
const GRPC_PATH: &str = "/xatu.EventIngester/CreateEvents";

struct ClientMetrics {
    started: CounterVec,
    handled: CounterVec,
    received: CounterVec,
    sent: CounterVec,
}

static CLIENT_METRICS: LazyLock<ClientMetrics> = LazyLock::new(|| {
    let labels = &["grpc_type", "grpc_service", "grpc_method"];
    ClientMetrics {
        started: metrics::counter_vec(
            "grpc_client_started_total",
            "Total number of RPCs started on the client.",
            labels,
        ),
        handled: metrics::counter_vec(
            "grpc_client_handled_total",
            "Total number of RPCs completed by the client, regardless of success or failure.",
            &["grpc_type", "grpc_service", "grpc_method", "grpc_code"],
        ),
        received: metrics::counter_vec(
            "grpc_client_msg_received_total",
            "Total number of RPC stream messages received by the client.",
            labels,
        ),
        sent: metrics::counter_vec(
            "grpc_client_msg_sent_total",
            "Total number of gRPC stream messages sent by the client.",
            labels,
        ),
    }
});

const UNARY: [&str; 3] = ["unary", GRPC_SERVICE, GRPC_METHOD];

struct CallCountedAsDeadlineExceededUnlessHandled {
    handled: bool,
}

impl CallCountedAsDeadlineExceededUnlessHandled {
    fn start() -> Self {
        let m = &*CLIENT_METRICS;
        m.started.with_label_values(&UNARY).inc();
        m.sent.with_label_values(&UNARY).inc();
        Self { handled: false }
    }

    fn handled(&mut self, code: Code) {
        self.handled = true;
        let m = &*CLIENT_METRICS;
        if code == Code::Ok {
            m.received.with_label_values(&UNARY).inc();
        }
        m.handled
            .with_label_values(&["unary", GRPC_SERVICE, GRPC_METHOD, code_name(code)])
            .inc();
    }
}

impl Drop for CallCountedAsDeadlineExceededUnlessHandled {
    fn drop(&mut self) {
        if !self.handled {
            self.handled(Code::DeadlineExceeded);
        }
    }
}

/// The gRPC name of `code`, as in `grpc_code` metric labels and `rpc error: code = <name>` texts.
pub fn code_name(code: Code) -> &'static str {
    match code {
        Code::Ok => "OK",
        Code::Cancelled => "Canceled",
        Code::Unknown => "Unknown",
        Code::InvalidArgument => "InvalidArgument",
        Code::DeadlineExceeded => "DeadlineExceeded",
        Code::NotFound => "NotFound",
        Code::AlreadyExists => "AlreadyExists",
        Code::PermissionDenied => "PermissionDenied",
        Code::ResourceExhausted => "ResourceExhausted",
        Code::FailedPrecondition => "FailedPrecondition",
        Code::Aborted => "Aborted",
        Code::OutOfRange => "OutOfRange",
        Code::Unimplemented => "Unimplemented",
        Code::Internal => "Internal",
        Code::Unavailable => "Unavailable",
        Code::DataLoss => "DataLoss",
        Code::Unauthenticated => "Unauthenticated",
    }
}

const RETRY_CODES: [Code; 5] = [
    Code::Unavailable,
    Code::Internal,
    Code::ResourceExhausted,
    Code::Unknown,
    Code::Cancelled,
];

impl Exporter {
    async fn export_group(&self, items: &[Arc<Queued>], propagation: Option<&Context>) -> Result<()> {
        let span = ExportSpan::start("XatuItemExporter.ExportItems", items.len());
        let mut call = CallCountedAsDeadlineExceededUnlessHandled::start();
        let res = self.send(items, propagation).await;
        call.handled(res.as_ref().err().map_or(Code::Ok, Status::code));
        let res = res.map_err(anyhow::Error::from);
        span.record(&res);
        res
    }

    async fn peer(&self) -> Option<&(String, u16)> {
        self.peer
            .get_or_init(|| async {
                let (host, port) = self.config.address.rsplit_once(':')?;
                let port: u16 = port.parse().ok()?;
                let addrs: Vec<_> = tokio::net::lookup_host(&self.config.address)
                    .await
                    .map_or_default(Iterator::collect);
                let ip = addrs
                    .iter()
                    .find(|a| a.is_ipv4())
                    .or(addrs.first())
                    .map_or_else(|| host.to_string(), |a| a.ip().to_string());
                Some((ip, port))
            })
            .await
            .as_ref()
    }

    async fn send(&self, items: &[Arc<Queued>], propagation: Option<&Context>) -> Result<(), Status> {
        let events = Events(items.to_vec());
        let max = if self.config.retry.enabled {
            self.config.retry.max_attempts.max(1)
        } else {
            1
        };
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut req = Request::new(events.clone());
            for (k, v) in &self.headers {
                req.metadata_mut().insert(k.clone(), v.clone());
            }
            let client_span = observability::grpc_client_context(propagation, GRPC_FULL_METHOD);
            if let Some(cx) = &client_span {
                for (k, v) in observability::injected(cx) {
                    if let (Ok(k), Ok(v)) = (MetadataKey::from_bytes(k.as_bytes()), v.parse()) {
                        req.metadata_mut().insert(k, v);
                    }
                }
            }
            let res = self.create_events(req).await;
            if client_span.is_some() {
                let (code, message) = res
                    .as_ref()
                    .err()
                    .map_or((Code::Ok, ""), |s| (s.code(), s.message()));
                let peer = if code == Code::Unavailable {
                    None
                } else {
                    self.peer().await
                };
                observability::grpc_client_end(client_span.as_ref(), peer, code, message);
            }
            match res {
                Ok(_) => return Ok(()),
                Err(status) if attempt < max && RETRY_CODES.contains(&status.code()) => {
                    tracing::warn!(attempt, error = %status, "Failed to export events. Retrying...");
                    let factor = 1u32.checked_shl(attempt - 1).unwrap_or(u32::MAX);
                    let backoff = self.config.retry.scalar.saturating_mul(factor);
                    tokio::time::sleep(backoff).await;
                }
                Err(status) => return Err(status),
            }
        }
    }
}

impl Exporter {
    async fn create_events(
        &self,
        req: Request<Events>,
    ) -> Result<tonic::Response<CreateEventsResponse>, Status> {
        let mut grpc = tonic::client::Grpc::new(self.channel.clone())
            .send_compressed(CompressionEncoding::Gzip)
            .accept_compressed(CompressionEncoding::Gzip)
            .max_decoding_message_size(usize::MAX)
            .max_encoding_message_size(usize::MAX);
        grpc.ready()
            .await
            .map_err(|e| Status::unknown(format!("Service was not ready: {e}")))?;
        let codec = tonic_prost::ProstCodec::<Events, CreateEventsResponse>::default();
        grpc.unary(req, PathAndQuery::from_static(GRPC_PATH), codec).await
    }
}

#[derive(Clone)]
struct Events(Vec<Arc<Queued>>);

impl Message for Events {
    fn encode_raw(&self, buf: &mut impl BufMut) {
        for q in &self.0 {
            encode_delimited(1, event_len(q), buf);
            encode_event(q, buf);
        }
    }

    fn merge_field(
        &mut self,
        tag: u32,
        wire_type: WireType,
        buf: &mut impl Buf,
        ctx: DecodeContext,
    ) -> Result<(), prost::DecodeError> {
        encoding::skip_field(wire_type, tag, buf, ctx)
    }

    fn encoded_len(&self) -> usize {
        self.0.iter().map(|q| delimited_len(1, event_len(q))).sum()
    }

    fn clear(&mut self) {
        self.0.clear();
    }
}

fn delimited_len(tag: u32, len: usize) -> usize {
    encoding::key_len(tag) + encoding::encoded_len_varint(len as u64) + len
}

fn encode_delimited(tag: u32, len: usize, buf: &mut impl BufMut) {
    encoding::encode_key(tag, WireType::LengthDelimited, buf);
    encoding::encode_varint(len as u64, buf);
}

fn additional_data(own: Option<&Meta>) -> Option<&AdditionalData> {
    own.and_then(|m| m.client.as_ref())
        .and_then(|c| c.additional_data.as_ref())
}

fn client_len(client: &ClientMeta, own: Option<&Meta>) -> usize {
    client.encoded_len() + additional_data(own).map_or(0, AdditionalData::encoded_len)
}

fn meta_len(client: &ClientMeta, own: Option<&Meta>) -> usize {
    delimited_len(1, client_len(client, own))
        + own
            .and_then(|m| m.server.as_ref())
            .map_or(0, |s| encoding::message::encoded_len(2, s))
}

fn event_len(q: &Queued) -> usize {
    let e = &q.event;
    let Some(client) = q.client.as_deref() else {
        return e.encoded_len();
    };
    let own = e.meta.as_ref();
    e.event
        .as_ref()
        .map_or(0, |h| encoding::message::encoded_len(1, h))
        + delimited_len(2, meta_len(client, own))
        + e.data.as_ref().map_or(0, Data::encoded_len)
}

fn encode_event(q: &Queued, buf: &mut impl BufMut) {
    let e = &q.event;
    let Some(client) = q.client.as_deref() else {
        return e.encode_raw(buf);
    };
    let own = e.meta.as_ref();
    if let Some(h) = &e.event {
        encoding::message::encode(1, h, buf);
    }
    encode_delimited(2, meta_len(client, own), buf);
    encode_delimited(1, client_len(client, own), buf);
    client.encode_raw(buf);
    if let Some(a) = additional_data(own) {
        a.encode(buf);
    }
    if let Some(s) = own.and_then(|m| m.server.as_ref()) {
        encoding::message::encode(2, s, buf);
    }
    if let Some(d) = &e.data {
        d.encode(buf);
    }
}

#[async_trait]
impl ItemExporter<Queued> for Exporter {
    async fn export_items(&self, items: &[Arc<Queued>]) -> Result<()> {
        self.export_group(items, None).await
    }

    async fn export_traceable_items(&self, items: &[Arc<Queued>], contexts: &[Context]) -> Result<()> {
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
    let channel = endpoint(&config.address, config.tls, &config.keep_alive)?.connect_lazy();
    let headers = metadata(&config.headers)?;
    let o = opts(
        config.max_queue_size,
        config.batch_timeout,
        config.export_timeout,
        config.max_export_batch_size,
        config.workers,
        shipping,
    );
    BatchSink::queued(
        name,
        SINK_TYPE,
        filter,
        Arc::new(Exporter {
            config,
            headers,
            channel,
            peer: tokio::sync::OnceCell::new(),
        }),
        o,
    )
    .map(BatchSink::reporting_admission)
}
