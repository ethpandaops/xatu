use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Result;
use secp256k1::SecretKey;
use tonic::{
    Request,
    codec::CompressionEncoding,
    metadata::{AsciiMetadataKey, AsciiMetadataValue},
    transport::Channel,
};
use xatu_common::{
    output::{Event, Sink},
    processor::BatchItemProcessor,
};
use xatu_proto::pbjson_types::Int64Value;
use xatu_proto::xatu::{
    ClientMeta, CoordinateExecutionNodeRecordsRequest, CoordinateExecutionNodeRecordsResponse,
    CoordinatedNodeRecord, CreateExecutionNodeRecordStatusRequest, DecoratedEvent, ExecutionNodeStatus,
    coordinator_client::CoordinatorClient, event::Name,
};

use crate::{bootstrap::Bootstrap, config::EthereumConfig, metrics::METRICS, peer::TxHashItem};

type FetchQueue = BatchItemProcessor<TxHashItem>;

pub(crate) struct Context {
    base_meta: ClientMeta,
    drift_ms: AtomicI64,
    sinks: Vec<Arc<dyn Sink>>,
    suppressors: Vec<Mutex<Suppressor>>,
    pub(crate) ethereum: EthereumConfig,
    pub(crate) capture_delay: Duration,
    pub(crate) key: SecretKey,
    pub(crate) client_name: String,
    pub(crate) status_reporter: Option<Arc<CoordinatorRpc>>,
    pub(crate) bootstrap: Option<Arc<Bootstrap>>,
    stopping: AtomicBool,
    fetch_queues: Mutex<Vec<Weak<FetchQueue>>>,
}

impl Context {
    pub(crate) fn new(
        base_meta: ClientMeta,
        sinks: Vec<Arc<dyn Sink>>,
        ethereum: EthereumConfig,
        capture_delay: Duration,
        key: SecretKey,
        status_reporter: Option<Arc<CoordinatorRpc>>,
        bootstrap: Option<Arc<Bootstrap>>,
    ) -> Self {
        let suppressors = sinks.iter().map(|_| Mutex::new(Suppressor::default())).collect();
        Self {
            base_meta,
            drift_ms: AtomicI64::new(0),
            sinks,
            suppressors,
            ethereum,
            capture_delay,
            key,
            client_name: format!(
                "{}/{}/{}-{}/rust",
                xatu_common::version::implementation_lower(),
                xatu_common::version::short(),
                xatu_common::version::os(),
                xatu_common::version::arch()
            ),
            status_reporter,
            bootstrap,
            stopping: AtomicBool::new(false),
            fetch_queues: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn stopping(&self) -> bool {
        self.stopping.load(Ordering::Acquire)
    }

    pub(crate) fn register_fetch_queue(&self, queue: &Arc<FetchQueue>) {
        let mut queues = self.fetch_queues.lock().unwrap_or_else(PoisonError::into_inner);
        queues.retain(|q| q.strong_count() > 0);
        queues.push(Arc::downgrade(queue));
    }

    pub(crate) async fn flush_fetch_queues(&self, timeout: Duration) {
        self.stopping.store(true, Ordering::Release);
        let queues: Vec<Arc<FetchQueue>> = self
            .fetch_queues
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .filter_map(|q| q.upgrade())
            .collect();
        let flush = futures::future::join_all(queues.iter().map(|q| q.shutdown()));
        let _ = tokio::time::timeout(timeout, flush).await;
    }

    pub(crate) fn sinks(&self) -> &[Arc<dyn Sink>] {
        &self.sinks
    }

    pub(crate) fn drift_ms(&self) -> i64 {
        self.drift_ms.load(Ordering::Relaxed)
    }

    pub(crate) fn set_drift_ms(&self, drift: i64) {
        self.drift_ms.store(drift, Ordering::Relaxed);
    }

    pub(crate) fn client_meta(&self) -> ClientMeta {
        let mut meta = self.base_meta.clone();
        let drift = self.drift_ms();
        meta.clock_drift = drift as u64;
        meta.clock_drift_ms = Some(Int64Value { value: drift });
        meta
    }

    pub(crate) async fn handle_event(&self, event: DecoratedEvent) {
        let network = event
            .meta
            .as_ref()
            .and_then(|m| m.client.as_ref())
            .and_then(|c| c.ethereum.as_ref())
            .and_then(|e| e.network.as_ref())
            .map_or(0, |n| n.id);
        let network = if network == 0 {
            "unknown".to_string()
        } else {
            network.to_string()
        };
        let name = event
            .event
            .as_ref()
            .and_then(|e| Name::try_from(e.name).ok())
            .map_or("unknown", |n| n.as_str_name());
        METRICS
            .decorated_events
            .with_label_values(&[name, network.as_str()])
            .inc();
        let event: Event = Arc::new(event);
        for (sink, suppressor) in self.sinks.iter().zip(&self.suppressors) {
            if let Err(e) = sink.handle_new_decorated_event(event.clone()).await {
                let allowed = suppressor
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .allow(Instant::now());
                if let Some(suppressed) = allowed {
                    tracing::error!(
                        error = %e,
                        sink = sink.sink_type(),
                        event_type = name,
                        suppressed,
                        "Failed to send event to sink"
                    );
                }
            }
        }
    }
}

#[derive(Default)]
struct Suppressor {
    last: Option<Instant>,
    suppressed: u64,
}

impl Suppressor {
    const WINDOW: Duration = Duration::from_secs(10);

    fn allow(&mut self, now: Instant) -> Option<u64> {
        if self
            .last
            .is_some_and(|last| now.duration_since(last) < Self::WINDOW)
        {
            self.suppressed += 1;
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.suppressed))
    }
}

pub(crate) struct CoordinatorRpc {
    client: CoordinatorClient<Channel>,
    headers: Vec<(AsciiMetadataKey, AsciiMetadataValue)>,
}

impl CoordinatorRpc {
    pub(crate) fn new(address: &str, tls: bool, headers: &HashMap<String, String>) -> Result<Self> {
        let endpoint = xatu_common::output::xatu::endpoint(
            address,
            tls,
            &xatu_common::output::xatu::KeepAliveConfig {
                enabled: Some(false),
                ..Default::default()
            },
        )?;
        let client = CoordinatorClient::new(endpoint.connect_lazy())
            .send_compressed(CompressionEncoding::Gzip)
            .accept_compressed(CompressionEncoding::Gzip);
        let headers = headers
            .iter()
            .map(|(k, v)| Ok((k.to_lowercase().parse()?, v.parse()?)))
            .collect::<Result<_>>()?;
        Ok(Self { client, headers })
    }

    fn request<T>(&self, msg: T) -> Request<T> {
        let mut req = Request::new(msg);
        for (k, v) in &self.headers {
            req.metadata_mut().insert(k.clone(), v.clone());
        }
        req
    }

    pub(crate) async fn report(&self, status: &ExecutionNodeStatus) -> Result<()> {
        tracing::debug!(record = %status.node_record, "found execution node status, sending to coordinator");
        let req = self.request(CreateExecutionNodeRecordStatusRequest {
            status: Some(status.clone()),
        });
        self.client
            .clone()
            .create_execution_node_record_status(req)
            .await?;
        let fork_hash = status
            .fork_id
            .as_ref()
            .map_or_else(String::new, |f| hex::encode(&f.hash));
        crate::metrics::XATU_METRICS
            .node_record_statuses
            .with_label_values(&[status.network_id.to_string(), format!("0x{fork_hash}")])
            .inc();
        Ok(())
    }

    pub(crate) async fn coordinate(
        &self,
        request: CoordinateExecutionNodeRecordsRequest,
    ) -> Result<CoordinateExecutionNodeRecordsResponse> {
        let req = self.request(request);
        Ok(self
            .client
            .clone()
            .coordinate_execution_node_records(req)
            .await?
            .into_inner())
    }
}

pub(crate) fn record(node_record: &str, connected: bool, attempts: u32) -> CoordinatedNodeRecord {
    CoordinatedNodeRecord {
        node_record: node_record.to_string(),
        connected,
        connection_attempts: attempts,
    }
}
