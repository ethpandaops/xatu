use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};

use anyhow::{Result, bail};
use async_trait::async_trait;
use tonic::{
    Request,
    codec::CompressionEncoding,
    metadata::{AsciiMetadataKey, AsciiMetadataValue},
    transport::Channel,
};
use xatu_common::{
    output::xatu::{KeepAliveConfig, endpoint},
    processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod},
};
use xatu_proto::xatu::{
    ConsensusNodeStatus, CreateConsensusNodeRecordStatusRequest, CreateExecutionNodeRecordStatusRequest,
    CreateNodeRecordsRequest, ExecutionNodeStatus, GetDiscoveryConsensusNodeRecordRequest,
    GetDiscoveryExecutionNodeRecordRequest, ListStalledConsensusNodeRecordsRequest,
    ListStalledExecutionNodeRecordsRequest, coordinator_client::CoordinatorClient,
};

use crate::config::CoordinatorConfig;

#[derive(Clone)]
pub(crate) struct Rpc {
    client: CoordinatorClient<Channel>,
    headers: Arc<Vec<(AsciiMetadataKey, AsciiMetadataValue)>>,
}

impl Rpc {
    pub(crate) fn new(address: &str, tls: bool, headers: &HashMap<String, String>) -> Result<Self> {
        if tls && address.rsplit_once(':').is_none() {
            bail!("fail to get host from address: address {address}: missing port in address");
        }
        let ep = endpoint(
            address,
            tls,
            &KeepAliveConfig {
                enabled: Some(false),
                ..Default::default()
            },
        )?;
        let client = CoordinatorClient::new(ep.connect_lazy())
            .send_compressed(CompressionEncoding::Gzip)
            .accept_compressed(CompressionEncoding::Gzip);
        let headers = headers
            .iter()
            .map(|(k, v)| Ok((k.to_lowercase().parse()?, v.parse()?)))
            .collect::<Result<_>>()?;
        Ok(Self {
            client,
            headers: Arc::new(headers),
        })
    }

    fn request<T>(&self, msg: T) -> Request<T> {
        let mut req = Request::new(msg);
        for (k, v) in self.headers.iter() {
            req.metadata_mut().insert(k.clone(), v.clone());
        }
        req
    }

    pub(crate) async fn create_node_records(&self, node_records: Vec<String>) -> Result<()> {
        self.client
            .clone()
            .create_node_records(self.request(CreateNodeRecordsRequest { node_records }))
            .await?;
        Ok(())
    }

    pub(crate) async fn list_stalled_execution(&self, page_size: i32) -> Result<Vec<String>> {
        let rsp = self
            .client
            .clone()
            .list_stalled_execution_node_records(
                self.request(ListStalledExecutionNodeRecordsRequest { page_size }),
            )
            .await?;
        Ok(rsp.into_inner().node_records)
    }

    pub(crate) async fn list_stalled_consensus(&self, page_size: i32) -> Result<Vec<String>> {
        let rsp = self
            .client
            .clone()
            .list_stalled_consensus_node_records(
                self.request(ListStalledConsensusNodeRecordsRequest { page_size }),
            )
            .await?;
        Ok(rsp.into_inner().node_records)
    }

    pub(crate) async fn create_execution_status(&self, status: ExecutionNodeStatus) -> Result<()> {
        self.client
            .clone()
            .create_execution_node_record_status(
                self.request(CreateExecutionNodeRecordStatusRequest { status: Some(status) }),
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn create_consensus_status(&self, status: ConsensusNodeStatus) -> Result<()> {
        self.client
            .clone()
            .create_consensus_node_record_status(
                self.request(CreateConsensusNodeRecordStatusRequest { status: Some(status) }),
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn discovery_execution_record(
        &self,
        network_ids: Vec<u64>,
        fork_id_hashes: Vec<Vec<u8>>,
    ) -> Result<String> {
        let rsp = self
            .client
            .clone()
            .get_discovery_execution_node_record(self.request(GetDiscoveryExecutionNodeRecordRequest {
                network_ids,
                fork_id_hashes,
            }))
            .await?;
        Ok(rsp.into_inner().node_record)
    }

    pub(crate) async fn discovery_consensus_record(
        &self,
        network_ids: Vec<u64>,
        fork_digests: Vec<Vec<u8>>,
    ) -> Result<String> {
        let rsp = self
            .client
            .clone()
            .get_discovery_consensus_node_record(self.request(GetDiscoveryConsensusNodeRecordRequest {
                network_ids,
                fork_digests,
            }))
            .await?;
        Ok(rsp.into_inner().node_record)
    }
}

pub(crate) struct Seen {
    pub(crate) at: Instant,
    pub(crate) resend: bool,
    pub(crate) counted: bool,
}

pub(crate) type SeenRecords = Arc<Mutex<HashMap<String, Seen>>>;

struct NodeRecordExporter {
    rpc: Rpc,
    seen: SeenRecords,
}

#[async_trait]
impl ItemExporter<String> for NodeRecordExporter {
    async fn export_items(&self, items: &[Arc<String>]) -> Result<()> {
        tracing::debug!(records = items.len(), "Sending batch of records to coordinator");
        let res = self
            .rpc
            .create_node_records(items.iter().map(|i| i.as_str().to_string()).collect())
            .await;
        if res.is_err() {
            let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
            for item in items {
                if let Some(entry) = seen.get_mut(item.as_str()) {
                    entry.resend = true;
                }
            }
        }
        res
    }
}

pub(crate) struct Client {
    pub(crate) rpc: Rpc,
    config: CoordinatorConfig,
    proc: Arc<BatchItemProcessor<String>>,
}

impl Client {
    pub(crate) fn new(config: &CoordinatorConfig, seen: SeenRecords) -> Result<Self> {
        let rpc = Rpc::new(&config.address, config.tls, &config.headers)?;
        let proc = BatchItemProcessor::new(
            Arc::new(NodeRecordExporter {
                rpc: rpc.clone(),
                seen,
            }),
            format!(
                "{}_discovery_coordinator",
                xatu_common::version::implementation_lower()
            ),
            Options {
                max_queue_size: config.max_queue_size,
                batch_timeout: config.batch_timeout,
                export_timeout: config.export_timeout,
                max_export_batch_size: config.max_export_batch_size,
                shipping_method: ShippingMethod::Async,
                workers: 5,
            },
        )?;
        Ok(Self {
            rpc,
            config: config.clone(),
            proc,
        })
    }

    pub(crate) async fn start(&self) {
        self.proc.start().await;
    }

    pub(crate) async fn stop(&self) -> Result<()> {
        self.proc.shutdown().await
    }

    pub(crate) async fn handle_new_node_record(&self, record: String) -> Result<()> {
        self.proc.write(vec![Arc::new(record)]).await
    }

    pub(crate) async fn list_stale_execution(&self) -> Result<Vec<String>> {
        self.rpc
            .list_stalled_execution(self.config.concurrent_execution_peers)
            .await
    }

    pub(crate) async fn list_stale_consensus(&self) -> Result<Vec<String>> {
        self.rpc
            .list_stalled_consensus(self.config.concurrent_consensus_peers)
            .await
    }
}
