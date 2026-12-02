use std::{
    collections::HashMap,
    fmt::Write as _,
    str::FromStr,
    sync::{Arc, Mutex, PoisonError},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use alloy_rlp::Bytes;
use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use discv5::Enr;
use reth_discv4::NodeRecord;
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

use crate::config::{COORDINATOR_TYPE_CLICKHOUSE, CoordinatorConfig};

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

/// Keeps discovered node records and chooses which to dial: a xatu server
/// coordinator (`xatu`) or a `discovery_node_record` table in `ClickHouse`
/// (`clickhouse`).
pub(crate) enum Client {
    Xatu(XatuClient),
    ClickHouse(ClickHouseStore),
}

impl Client {
    pub(crate) async fn new(config: &CoordinatorConfig, seen: SeenRecords) -> Result<Self> {
        if config.r#type == COORDINATOR_TYPE_CLICKHOUSE {
            return Ok(Self::ClickHouse(ClickHouseStore::new(config).await?));
        }
        Ok(Self::Xatu(XatuClient::new(config, seen)?))
    }

    pub(crate) async fn start(&self) {
        if let Self::Xatu(c) = self {
            c.proc.start().await;
        }
    }

    pub(crate) async fn stop(&self) -> Result<()> {
        match self {
            Self::Xatu(c) => c.proc.shutdown().await,
            Self::ClickHouse(_) => Ok(()),
        }
    }

    pub(crate) async fn handle_new_node_record(&self, record: String) -> Result<()> {
        match self {
            Self::Xatu(c) => c.proc.write(vec![Arc::new(record)]).await,
            Self::ClickHouse(s) => s.handle_new_node_record(&record).await,
        }
    }

    pub(crate) async fn list_stale_execution(&self) -> Result<Vec<String>> {
        match self {
            Self::Xatu(c) => {
                c.rpc
                    .list_stalled_execution(c.config.concurrent_execution_peers)
                    .await
            }
            Self::ClickHouse(s) => s.checkout(false, s.concurrent_execution_peers).await,
        }
    }

    pub(crate) async fn list_stale_consensus(&self) -> Result<Vec<String>> {
        match self {
            Self::Xatu(c) => {
                c.rpc
                    .list_stalled_consensus(c.config.concurrent_consensus_peers)
                    .await
            }
            Self::ClickHouse(s) => s.checkout(true, s.concurrent_consensus_peers).await,
        }
    }

    pub(crate) async fn handle_execution_status(&self, status: ExecutionNodeStatus) -> Result<()> {
        match self {
            Self::Xatu(c) => c.rpc.create_execution_status(status).await,
            Self::ClickHouse(s) => s.connected(&status.node_record, false).await,
        }
    }

    pub(crate) async fn handle_consensus_status(&self, status: ConsensusNodeStatus) -> Result<()> {
        match self {
            Self::Xatu(c) => c.rpc.create_consensus_status(status).await,
            Self::ClickHouse(s) => s.connected(&status.node_record, true).await,
        }
    }
}

pub(crate) struct XatuClient {
    rpc: Rpc,
    config: CoordinatorConfig,
    proc: Arc<BatchItemProcessor<String>>,
}

impl XatuClient {
    fn new(config: &CoordinatorConfig, seen: SeenRecords) -> Result<Self> {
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
}

const CREATE_NODE_RECORD_TABLE: &str = "CREATE TABLE IF NOT EXISTS discovery_node_record (
\tenr String,
\tconsensus UInt8,
\tdial_attempts UInt32,
\tlast_dial_time DateTime64(3),
\tlast_connect_time DateTime64(3),
\tversion UInt64
) ENGINE = ReplacingMergeTree(version) ORDER BY enr";

/// The xatu server coordinator's choice of records to dial: not dialed in the
/// last minute, not connected in the last day, and dialed fewer than 1000 times
/// in a row.
const SELECT_STALE_NODE_RECORDS: &str = "SELECT enr, dial_attempts, toUnixTimestamp64Milli(last_connect_time)
FROM discovery_node_record FINAL
WHERE consensus = {consensus:UInt8}
\tAND dial_attempts < 1000
\tAND last_dial_time < now64(3) - INTERVAL 1 MINUTE
\tAND last_connect_time < now64(3) - INTERVAL 1 DAY
ORDER BY last_dial_time
LIMIT {max_records:UInt32}";

struct NodeRecordRow<'a> {
    enr: &'a str,
    consensus: bool,
    dial_attempts: u32,
    last_dial_ms: i64,
    last_connect_ms: i64,
}

pub(crate) struct ClickHouseStore {
    client: clickhouse::Client,
    concurrent_execution_peers: i32,
    concurrent_consensus_peers: i32,
}

fn unix_millis(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Whether `record` parses as a node record and, if so, whether it carries an
/// `eth2` entry (a consensus node). `None` for records that do not parse.
fn classify(record: &str) -> Option<bool> {
    if record.starts_with("enode://") {
        return NodeRecord::from_str(record).ok().map(|_| false);
    }
    let enr = Enr::from_str(record).ok()?;
    Some(enr.get_decodable::<Bytes>("eth2").is_some_and(|b| b.is_ok()))
}

impl ClickHouseStore {
    async fn new(config: &CoordinatorConfig) -> Result<Self> {
        let client = xatu_clickhouse::dsn::client(&config.clickhouse.dsn)
            .map_err(|e| anyhow!("parsing clickhouse dsn: {e}"))?;
        client
            .query(CREATE_NODE_RECORD_TABLE)
            .execute()
            .await
            .map_err(|e| anyhow!("creating discovery_node_record table: {e}"))?;
        Ok(Self {
            client,
            concurrent_execution_peers: config.concurrent_execution_peers,
            concurrent_consensus_peers: config.concurrent_consensus_peers,
        })
    }

    /// Inserts the record at version 0, so a record that has already been
    /// dialed keeps its newer row. Unparseable records are skipped, as the xatu
    /// server coordinator does.
    async fn handle_new_node_record(&self, record: &str) -> Result<()> {
        let Some(consensus) = classify(record) else {
            return Ok(());
        };
        self.write(
            0,
            &[NodeRecordRow {
                enr: record,
                consensus,
                dial_attempts: 0,
                last_dial_ms: 0,
                last_connect_ms: 0,
            }],
        )
        .await
    }

    async fn checkout(&self, consensus: bool, limit: i32) -> Result<Vec<String>> {
        let now = SystemTime::now();
        let rows: Vec<(String, u32, i64)> = self
            .client
            .query(SELECT_STALE_NODE_RECORDS)
            .param("consensus", u8::from(consensus))
            .param("max_records", limit)
            .fetch_all()
            .await
            .map_err(|e| anyhow!("reading stale node records: {e}"))?;
        if rows.is_empty() {
            return Ok(Vec::new());
        }
        let updated: Vec<NodeRecordRow<'_>> = rows
            .iter()
            .map(|(enr, dial_attempts, last_connect_ms)| NodeRecordRow {
                enr,
                consensus,
                dial_attempts: dial_attempts + 1,
                last_dial_ms: unix_millis(now),
                last_connect_ms: *last_connect_ms,
            })
            .collect();
        self.write(version(now), &updated).await?;
        Ok(rows.into_iter().map(|(enr, _, _)| enr).collect())
    }

    async fn connected(&self, enr: &str, consensus: bool) -> Result<()> {
        let now = SystemTime::now();
        self.write(
            version(now),
            &[NodeRecordRow {
                enr,
                consensus,
                dial_attempts: 0,
                last_dial_ms: unix_millis(now),
                last_connect_ms: unix_millis(now),
            }],
        )
        .await
    }

    async fn write(&self, version: u64, rows: &[NodeRecordRow<'_>]) -> Result<()> {
        let mut sql = String::from(
            "INSERT INTO discovery_node_record \
             (enr, consensus, dial_attempts, last_dial_time, last_connect_time, version) VALUES ",
        );
        for (i, _) in rows.iter().enumerate() {
            if i > 0 {
                sql.push_str(", ");
            }
            let _ = write!(
                sql,
                "(?, ?, ?, fromUnixTimestamp64Milli(?), fromUnixTimestamp64Milli(?), ?)"
            );
        }
        let mut query = self.client.query(&sql);
        for row in rows {
            query = query
                .bind(row.enr)
                .bind(u8::from(row.consensus))
                .bind(row.dial_attempts)
                .bind(row.last_dial_ms)
                .bind(row.last_connect_ms)
                .bind(version);
        }
        query
            .execute()
            .await
            .map_err(|e| anyhow!("writing node records: {e}"))
    }
}

fn version(now: SystemTime) -> u64 {
    now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
}
