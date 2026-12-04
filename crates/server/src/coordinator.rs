use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use prometheus::CounterVec;
use rand::Rng;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tonic::{Request, Response, Status};
use xatu_common::processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod};
use xatu_proto::xatu::{
    CannonLocation, CannonType, ConsensusNodeStatus, CoordinateConsensusNodeRecordsRequest,
    CoordinateConsensusNodeRecordsResponse, CoordinateExecutionNodeRecordsRequest,
    CoordinateExecutionNodeRecordsResponse, CreateConsensusNodeRecordStatusRequest,
    CreateConsensusNodeRecordStatusResponse, CreateConsensusNodeRecordStatusesRequest,
    CreateConsensusNodeRecordStatusesResponse, CreateExecutionNodeRecordStatusRequest,
    CreateExecutionNodeRecordStatusResponse, CreateNodeRecordsRequest, CreateNodeRecordsResponse,
    GetCannonLocationRequest, GetCannonLocationResponse, GetDiscoveryConsensusNodeRecordRequest,
    GetDiscoveryConsensusNodeRecordResponse, GetDiscoveryExecutionNodeRecordRequest,
    GetDiscoveryExecutionNodeRecordResponse, GetDiscoveryNodeRecordRequest, GetDiscoveryNodeRecordResponse,
    GetRelayMonitorLocationRequest, GetRelayMonitorLocationResponse, ListStalledConsensusNodeRecordsRequest,
    ListStalledConsensusNodeRecordsResponse, ListStalledExecutionNodeRecordsRequest,
    ListStalledExecutionNodeRecordsResponse, RelayMonitorLocation, RelayMonitorType,
    UpsertCannonLocationRequest, UpsertCannonLocationResponse, UpsertRelayMonitorLocationRequest,
    UpsertRelayMonitorLocationResponse, cannon_location, coordinator_server::Coordinator,
    relay_monitor_location,
};

use crate::{
    geoip::{Precision, Provider},
    grpc::observe,
    persistence::{Activity, Client, ConsensusStatus, ExecutionStatus, NodeRecord},
};

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub enabled: bool,
    pub node_record: NodeRecordConfig,
    pub auth: AuthConfig,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NodeRecordConfig {
    pub max_queue_size: usize,
    #[serde(with = "xatu_common::duration")]
    pub batch_timeout: Duration,
    #[serde(with = "xatu_common::duration")]
    pub export_timeout: Duration,
    pub max_export_batch_size: usize,
}

impl Default for NodeRecordConfig {
    fn default() -> Self {
        Self {
            max_queue_size: 51200,
            batch_timeout: Duration::from_secs(5),
            export_timeout: Duration::from_secs(30),
            max_export_batch_size: 512,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct AuthConfig {
    pub enabled: Option<bool>,
    pub secret: String,
}

impl Default for AuthConfig {
    fn default() -> Self {
        Self {
            enabled: Some(false),
            secret: String::new(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.auth.enabled == Some(true) && self.auth.secret.is_empty() {
            bail!("invalid auth config: secret is required");
        }
        Ok(())
    }
}

struct Metrics {
    node_records: CounterVec,
    invalid_node_records: CounterVec,
    execution_statuses: CounterVec,
    consensus_statuses: CounterVec,
}

static METRICS: LazyLock<Metrics> = LazyLock::new(|| Metrics {
    node_records: xatu_common::metrics::counter_vec(
        "xatu_server_coordinator_node_records_received_total",
        "Total number of node records received",
        &["sentry_id"],
    ),
    invalid_node_records: xatu_common::metrics::counter_vec(
        "xatu_server_coordinator_node_records_invalid_total",
        "Total number of node records skipped because they failed to parse",
        &["sentry_id"],
    ),
    execution_statuses: xatu_common::metrics::counter_vec(
        "xatu_server_coordinator_execution_node_record_statuses_received_total",
        "Total number of execution node record statuses received",
        &["sentry_id", "result", "network_id", "fork_id_hash"],
    ),
    consensus_statuses: xatu_common::metrics::counter_vec(
        "xatu_server_coordinator_consensus_node_record_statuses_received_total",
        "Total number of consensus node record statuses received",
        &["sentry_id", "result", "network_id", "fork_digest"],
    ),
});

struct NodeRecordExporter {
    client: Arc<Client>,
}

#[async_trait]
impl ItemExporter<NodeRecord> for NodeRecordExporter {
    async fn export_items(&self, items: &[Arc<NodeRecord>]) -> Result<()> {
        tracing::debug!(
            component = "node_record",
            items = items.len(),
            "Sending batch of node records to db"
        );
        let records: Vec<NodeRecord> = items.iter().map(|r| (**r).clone()).collect();
        self.client.insert_node_records(&records).await
    }
}

macro_rules! cannon_types {
    ($($ty:ident => $variant:ident,)*) => {
        fn marshal_cannon(msg: &CannonLocation) -> Result<(String, String)> {
            let typ = enum_name(CannonType::try_from(msg.r#type).ok().map(|t| t.as_str_name()), msg.r#type);
            let data = msg.data.as_ref();
            let value = match typ.as_str() {
                $(stringify!($ty) => match data {
                    Some(cannon_location::Data::$variant(d)) => json(d)?,
                    _ => "{}".to_string(),
                },)*
                _ => bail!("unknown type: {typ}"),
            };
            Ok((typ, value))
        }

        fn unmarshal_cannon(network_id: &str, typ: &str, value: &str) -> Result<CannonLocation> {
            let data = match typ {
                $(stringify!($ty) => cannon_location::Data::$variant(parse(value)?),)*
                _ => bail!("unknown type: {typ}"),
            };
            Ok(CannonLocation {
                network_id: network_id.to_string(),
                r#type: CannonType::from_str_name(typ).map_or(0, |t| t as i32),
                data: Some(data),
            })
        }
    };
}

fn enum_name(name: Option<&str>, value: i32) -> String {
    name.map_or_else(|| value.to_string(), str::to_string)
}

fn json<T: Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| anyhow!("failed to marshal location: {e}"))
}

fn parse<T: DeserializeOwned>(v: &str) -> Result<T> {
    serde_json::from_str(v).map_err(|e| anyhow!("failed to unmarshal location: {e}"))
}

cannon_types! {
    BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT => EthV2BeaconBlockVoluntaryExit,
    BEACON_API_ETH_V2_BEACON_BLOCK_PROPOSER_SLASHING => EthV2BeaconBlockProposerSlashing,
    BEACON_API_ETH_V2_BEACON_BLOCK_DEPOSIT => EthV2BeaconBlockDeposit,
    BEACON_API_ETH_V2_BEACON_BLOCK_ATTESTER_SLASHING => EthV2BeaconBlockAttesterSlashing,
    BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_TRANSACTION => EthV2BeaconBlockExecutionTransaction,
    BEACON_API_ETH_V2_BEACON_BLOCK_BLS_TO_EXECUTION_CHANGE => EthV2BeaconBlockBlsToExecutionChange,
    BEACON_API_ETH_V2_BEACON_BLOCK_WITHDRAWAL => EthV2BeaconBlockWithdrawal,
    BEACON_API_ETH_V2_BEACON_BLOCK => EthV2BeaconBlock,
    BEACON_API_ETH_V1_BEACON_BLOB_SIDECAR => EthV1BeaconBlobSidecar,
    BEACON_API_ETH_V1_PROPOSER_DUTY => EthV1BeaconProposerDuty,
    BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION => EthV2BeaconBlockElaboratedAttestation,
    BEACON_API_ETH_V1_BEACON_VALIDATORS => EthV1BeaconValidators,
    BEACON_API_ETH_V1_BEACON_COMMITTEE => EthV1BeaconCommittee,
    BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE => EthV1BeaconSyncCommittee,
    BEACON_API_ETH_V2_BEACON_BLOCK_SYNC_AGGREGATE => EthV2BeaconBlockSyncAggregate,
    BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_DEPOSIT => EthV2BeaconBlockExecutionRequestDeposit,
    BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_WITHDRAWAL => EthV2BeaconBlockExecutionRequestWithdrawal,
    BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_CONSOLIDATION => EthV2BeaconBlockExecutionRequestConsolidation,
    BEACON_API_ETH_V1_BEACON_BLOCK_REWARD => EthV1BeaconBlockReward,
    BEACON_API_ETH_V1_BEACON_ATTESTATION_REWARD => EthV1BeaconAttestationReward,
    BEACON_API_ETH_V1_BEACON_PHASE0_REWARD => EthV1BeaconPhase0Reward,
    BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE_REWARD => EthV1BeaconSyncCommitteeReward,
    BEACON_API_ETH_V1_BEACON_STATE_RANDAO => EthV1BeaconStateRandao,
    BEACON_API_ETH_V1_BEACON_STATE_FINALITY_CHECKPOINT => EthV1BeaconStateFinalityCheckpoint,
    BEACON_API_ETH_V1_BEACON_STATE_PENDING_DEPOSIT => EthV1BeaconStatePendingDeposit,
    BEACON_API_ETH_V1_BEACON_STATE_PENDING_PARTIAL_WITHDRAWAL => EthV1BeaconStatePendingPartialWithdrawal,
    BEACON_API_ETH_V1_BEACON_STATE_PENDING_CONSOLIDATION => EthV1BeaconStatePendingConsolidation,
    BEACON_API_ETH_V1_BEACON_STATE_PTC_MEMBER => EthV1BeaconStatePtcMember,
    BEACON_API_ETH_V1_BEACON_STATE_BUILDER => EthV1BeaconStateBuilder,
    BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_PAYMENT => EthV1BeaconStateBuilderPendingPayment,
    BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_WITHDRAWAL => EthV1BeaconStateBuilderPendingWithdrawal,
    BEACON_API_ETH_V1_BEACON_STATE_EXECUTION_PAYLOAD_AVAILABILITY => EthV1BeaconStateExecutionPayloadAvailability,
    BEACON_API_ETH_V2_BEACON_BLOCK_GRAFFITI => EthV2BeaconBlockGraffiti,
    EXECUTION_CANONICAL_BLOCK => ExecutionCanonicalBlock,
    EXECUTION_CANONICAL_TRANSACTION => ExecutionCanonicalTransaction,
    EXECUTION_CANONICAL_LOGS => ExecutionCanonicalLogs,
    EXECUTION_CANONICAL_TRACES => ExecutionCanonicalTraces,
    EXECUTION_CANONICAL_NATIVE_TRANSFERS => ExecutionCanonicalNativeTransfers,
    EXECUTION_CANONICAL_ERC20_TRANSFERS => ExecutionCanonicalErc20Transfers,
    EXECUTION_CANONICAL_ERC721_TRANSFERS => ExecutionCanonicalErc721Transfers,
    EXECUTION_CANONICAL_CONTRACTS => ExecutionCanonicalContracts,
    EXECUTION_CANONICAL_BALANCE_DIFFS => ExecutionCanonicalBalanceDiffs,
    EXECUTION_CANONICAL_STORAGE_DIFFS => ExecutionCanonicalStorageDiffs,
    EXECUTION_CANONICAL_NONCE_DIFFS => ExecutionCanonicalNonceDiffs,
    EXECUTION_CANONICAL_BALANCE_READS => ExecutionCanonicalBalanceReads,
    EXECUTION_CANONICAL_STORAGE_READS => ExecutionCanonicalStorageReads,
    EXECUTION_CANONICAL_NONCE_READS => ExecutionCanonicalNonceReads,
    EXECUTION_CANONICAL_FOUR_BYTE_COUNTS => ExecutionCanonicalFourByteCounts,
    EXECUTION_CANONICAL_ADDRESS_APPEARANCES => ExecutionCanonicalAddressAppearances,
    BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST => EthV2BeaconBlockAccessList,
    BEACON_API_ETH_V2_BEACON_BLOCK_PAYLOAD_ATTESTATION => EthV2BeaconBlockPayloadAttestation,
    BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_PAYLOAD_BID => EthV2BeaconBlockExecutionPayloadBid,
    BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_DEPOSIT => EthV2BeaconBlockExecutionRequestBuilderDeposit,
    BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_EXIT => EthV2BeaconBlockExecutionRequestBuilderExit,
    BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST_SUMMARY => EthV2BeaconBlockAccessListSummary,
}

fn marshal_relay(msg: &RelayMonitorLocation) -> Result<(String, String)> {
    let typ = RelayMonitorType::try_from(msg.r#type).ok();
    let (name, value) = match (typ, msg.data.as_ref()) {
        (Some(RelayMonitorType::RelayMonitorBidTrace), Some(relay_monitor_location::Data::BidTrace(d))) => {
            ("RELAY_MONITOR_BID_TRACE", json(d)?)
        }
        (Some(RelayMonitorType::RelayMonitorBidTrace), _) => ("RELAY_MONITOR_BID_TRACE", String::new()),
        (
            Some(RelayMonitorType::RelayMonitorPayloadDelivered),
            Some(relay_monitor_location::Data::PayloadDelivered(d)),
        ) => ("RELAY_MONITOR_PAYLOAD_DELIVERED", json(d)?),
        (Some(RelayMonitorType::RelayMonitorPayloadDelivered), _) => {
            ("RELAY_MONITOR_PAYLOAD_DELIVERED", String::new())
        }
        _ => bail!(
            "unknown type: {}",
            enum_name(typ.map(|t| t.as_str_name()), msg.r#type)
        ),
    };
    Ok((name.to_string(), value))
}

fn unmarshal_relay(
    req: &GetRelayMonitorLocationRequest,
    typ: &str,
    value: &str,
) -> Result<RelayMonitorLocation> {
    let (t, data) = match typ {
        "RELAY_MONITOR_BID_TRACE" => (
            RelayMonitorType::RelayMonitorBidTrace,
            relay_monitor_location::Data::BidTrace(parse(value)?),
        ),
        "RELAY_MONITOR_PAYLOAD_DELIVERED" => (
            RelayMonitorType::RelayMonitorPayloadDelivered,
            relay_monitor_location::Data::PayloadDelivered(parse(value)?),
        ),
        _ => bail!("unknown type: {typ}"),
    };
    Ok(RelayMonitorLocation {
        meta_network_name: req.meta_network_name.clone(),
        meta_client_name: req.meta_client_name.clone(),
        relay_name: req.relay_name.clone(),
        r#type: t as i32,
        data: Some(data),
    })
}

fn internal(context: &str, e: impl std::fmt::Display) -> Status {
    Status::internal(format!("{context}: {e}"))
}

fn consensus_status(st: &ConsensusNodeStatus) -> ConsensusStatus {
    ConsensusStatus {
        enr: st.node_record.clone(),
        node_id: st.node_id.clone(),
        peer_id: st.peer_id.clone(),
        name: st.name.clone(),
        fork_digest: st.fork_digest.clone(),
        next_fork_digest: st.next_fork_digest.clone(),
        finalized_root: st.finalized_root.clone(),
        finalized_epoch: st.finalized_epoch.clone(),
        head_root: st.head_root.clone(),
        head_slot: st.head_slot.clone(),
        cgc: st.cgc.clone(),
        network_id: st.network_id.to_string(),
    }
}

fn hex0x(b: &[u8]) -> String {
    format!("0x{}", hex::encode(b))
}

fn clamp_limit(limit: u32, targeted: usize) -> u32 {
    let limit = match limit {
        0 => 100,
        l if l > 1000 => 1000,
        l => l,
    };
    limit.wrapping_sub(targeted as u32)
}

/// The `xatu.Coordinator` gRPC service backed by PostgreSQL.
pub struct CoordinatorService {
    config: Config,
    client: Arc<Client>,
    geo: Option<Arc<Provider>>,
    node_records: Arc<BatchItemProcessor<NodeRecord>>,
}

impl CoordinatorService {
    pub fn new(config: Config, client: Arc<Client>, geo: Option<Arc<Provider>>) -> Result<Self> {
        let opts = Options {
            max_queue_size: config.node_record.max_queue_size,
            batch_timeout: config.node_record.batch_timeout,
            export_timeout: config.node_record.export_timeout,
            max_export_batch_size: config.node_record.max_export_batch_size,
            shipping_method: ShippingMethod::Async,
            workers: 5,
        };
        let node_records = BatchItemProcessor::new(
            Arc::new(NodeRecordExporter {
                client: client.clone(),
            }),
            format!(
                "{}_coordinator_node_record",
                xatu_common::version::implementation_lower()
            ),
            opts,
        )?;
        Ok(Self {
            config,
            client,
            geo,
            node_records,
        })
    }

    pub async fn start(&self) {
        self.node_records.start().await;
    }

    pub async fn stop(&self) {
        if let Err(e) = self.node_records.shutdown().await {
            tracing::error!(component = "node_record", error = %e, "failed to shutdown processor");
        }
        tracing::info!(component = "node_record", "Component stopped");
    }

    fn check_auth<T>(&self, req: &Request<T>) -> Result<(), Status> {
        if self.config.auth.enabled != Some(true) {
            return Ok(());
        }
        let Some(header) = req.metadata().get("authorization") else {
            return Err(Status::unauthenticated("missing authorization header"));
        };
        let token = header.to_str().unwrap_or_default();
        if token.is_empty() {
            return Err(Status::unauthenticated("empty authorization header"));
        }
        let parts: Vec<&str> = token.split(' ').collect();
        if parts.len() != 2 {
            return Err(Status::unauthenticated("invalid authorization header"));
        }
        if parts[1] != self.config.auth.secret {
            return Err(Status::unauthenticated("invalid secret"));
        }
        Ok(())
    }

    fn enrich(&self, record: &mut NodeRecord) {
        let Some(geo) = &self.geo else {
            return;
        };
        let Some(ip) = record.ip4.or(record.ip6) else {
            return;
        };
        let res = match geo.lookup_ip(ip, Precision::Full) {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!("server/module" = "coordinator", ip = %ip, error = %e, "failed to lookup geoip data");
                return;
            }
        };
        if res.longitude == 0.0 && res.latitude == 0.0 {
            return;
        }
        record.geo_city = Some(res.city_name);
        record.geo_country = Some(res.country_name);
        record.geo_country_code = Some(res.country_code);
        record.geo_continent_code = Some(res.continent_code);
        record.geo_longitude = Some(res.longitude);
        record.geo_latitude = Some(res.latitude);
        record.geo_autonomous_system_number = Some(res.autonomous_system_number as i32);
        record.geo_autonomous_system_organization = Some(res.autonomous_system_organization);
    }

    fn random_record(records: Result<Vec<String>>, context: &str) -> Result<String, Status> {
        let records = records.map_err(|e| internal(context, e))?;
        if records.is_empty() {
            return Err(Status::not_found("no records found"));
        }
        let idx = rand::rng().random_range(0..records.len());
        Ok(records[idx].clone())
    }

    async fn coordinate(
        &self,
        client_id: &str,
        records: &[xatu_proto::xatu::CoordinatedNodeRecord],
        limit: u32,
        keep: impl Fn(&xatu_proto::xatu::CoordinatedNodeRecord) -> bool,
        fetch: impl AsyncFnOnce(Vec<String>, i64) -> Result<Vec<String>>,
        context: &str,
    ) -> Result<Vec<String>, Status> {
        if client_id.is_empty() {
            return Err(Status::invalid_argument("client id is required"));
        }
        let mut targeted = Vec::new();
        let mut ignored = Vec::new();
        let mut activities = Vec::new();
        for r in records {
            activities.push(Activity {
                enr: r.node_record.clone(),
                client_id: client_id.to_string(),
                connected: r.connected,
            });
            if keep(r) {
                targeted.push(r.node_record.clone());
            }
            ignored.push(r.node_record.clone());
        }
        let limit = clamp_limit(limit, targeted.len());
        if limit > 0 {
            let new = fetch(ignored, i64::from(limit))
                .await
                .map_err(|e| internal(context, e))?;
            for enr in new {
                activities.push(Activity {
                    enr: enr.clone(),
                    client_id: client_id.to_string(),
                    connected: false,
                });
                targeted.push(enr);
            }
        }
        if !activities.is_empty() {
            self.client
                .upsert_node_record_activities(&activities)
                .await
                .map_err(|e| internal("failed to upsert node record activities to db", e))?;
        }
        Ok(targeted)
    }
}

const SERVICE: &str = "xatu.Coordinator";
const MAX_EXECUTION_CONNECTION_ATTEMPTS: u32 = 3;

#[tonic::async_trait]
impl Coordinator for CoordinatorService {
    async fn create_node_records(
        &self,
        request: Request<CreateNodeRecordsRequest>,
    ) -> Result<Response<CreateNodeRecordsResponse>, Status> {
        observe(SERVICE, "CreateNodeRecords", async {
            self.check_auth(&request)?;
            for record in &request.get_ref().node_records {
                METRICS.node_records.with_label_values(&["unknown"]).inc();
                let parsed = match crate::enr::parse(record) {
                    Ok(parsed) => parsed,
                    Err(e) => {
                        METRICS.invalid_node_records.with_label_values(&["unknown"]).inc();
                        tracing::warn!(record = %record, error = %format!("{e:#}"), "Skipping invalid node record");
                        continue;
                    }
                };
                let mut row = NodeRecord::from_enr(parsed);
                self.enrich(&mut row);
                if let Err(e) = self.node_records.write(vec![Arc::new(row)]).await {
                    tracing::error!(component = "node_record", error = %e, "failed to write record");
                }
            }
            Ok(Response::new(CreateNodeRecordsResponse {}))
        })
        .await
    }

    async fn list_stalled_execution_node_records(
        &self,
        request: Request<ListStalledExecutionNodeRecordsRequest>,
    ) -> Result<Response<ListStalledExecutionNodeRecordsResponse>, Status> {
        observe(SERVICE, "ListStalledExecutionNodeRecords", async {
            self.check_auth(&request)?;
            let size = match request.get_ref().page_size {
                0 => 100,
                s => s.min(1000),
            };
            let node_records = self
                .client
                .checkout_stalled_node_records(false, i64::from(size))
                .await
                .map_err(|e| internal("failed to get stalled execution node records from db", e))?;
            Ok(Response::new(ListStalledExecutionNodeRecordsResponse {
                node_records,
            }))
        })
        .await
    }

    #[allow(deprecated, reason = "total_difficulty is still persisted")]
    async fn create_execution_node_record_status(
        &self,
        request: Request<CreateExecutionNodeRecordStatusRequest>,
    ) -> Result<Response<CreateExecutionNodeRecordStatusResponse>, Status> {
        observe(SERVICE, "CreateExecutionNodeRecordStatus", async {
            self.check_auth(&request)?;
            let Some(s) = request.get_ref().status.as_ref() else {
                return Err(Status::invalid_argument("status is required"));
            };
            let mut st = ExecutionStatus {
                enr: s.node_record.clone(),
                name: s.name.clone(),
                protocol_version: s.protocol_version.to_string(),
                network_id: s.network_id.to_string(),
                total_difficulty: s.total_difficulty.clone(),
                head: s.head.clone(),
                genesis: s.genesis.clone(),
                ..Default::default()
            };
            if let Some(f) = &s.fork_id {
                st.fork_id_hash.clone_from(&f.hash);
                st.fork_id_next = f.next.to_string();
            }
            if !s.capabilities.is_empty() {
                st.capabilities = s
                    .capabilities
                    .iter()
                    .map(|c| format!("{}/{}", c.name, c.version))
                    .collect::<Vec<_>>()
                    .join(",");
            }
            let res = self.client.insert_node_record_execution(&st).await;
            let result = if res.is_ok() { "success" } else { "error" };
            METRICS
                .execution_statuses
                .with_label_values(&["unknown", result, &st.network_id, &hex0x(&st.fork_id_hash)])
                .inc();
            res.map_err(|e| internal("failed to insert node record execution", e))?;
            self.client
                .update_node_record_connected(&st.enr, None)
                .await
                .map_err(|e| internal("failed to update node record", e))?;
            Ok(Response::new(CreateExecutionNodeRecordStatusResponse {}))
        })
        .await
    }

    async fn coordinate_execution_node_records(
        &self,
        request: Request<CoordinateExecutionNodeRecordsRequest>,
    ) -> Result<Response<CoordinateExecutionNodeRecordsResponse>, Status> {
        observe(SERVICE, "CoordinateExecutionNodeRecords", async {
            self.check_auth(&request)?;
            let req = request.get_ref();
            let node_records = self
                .coordinate(
                    &req.client_id,
                    &req.node_records,
                    req.limit,
                    |r| r.connected || r.connection_attempts < MAX_EXECUTION_CONNECTION_ATTEMPTS,
                    async |ignored, limit| {
                        self.client
                            .list_available_execution_node_records(
                                &req.client_id,
                                &ignored,
                                &req.network_ids,
                                &req.fork_id_hashes,
                                &req.capabilities,
                                limit,
                            )
                            .await
                    },
                    "failed to get available execution node records from db",
                )
                .await?;
            Ok(Response::new(CoordinateExecutionNodeRecordsResponse {
                node_records,
                retry_delay: 5,
            }))
        })
        .await
    }

    async fn list_stalled_consensus_node_records(
        &self,
        request: Request<ListStalledConsensusNodeRecordsRequest>,
    ) -> Result<Response<ListStalledConsensusNodeRecordsResponse>, Status> {
        observe(SERVICE, "ListStalledConsensusNodeRecords", async {
            self.check_auth(&request)?;
            let size = match request.get_ref().page_size {
                0 => 100,
                s => s.min(1000),
            };
            let node_records = self
                .client
                .checkout_stalled_node_records(true, i64::from(size))
                .await
                .map_err(|e| internal("failed to get stalled consensus node records from db", e))?;
            Ok(Response::new(ListStalledConsensusNodeRecordsResponse {
                node_records,
            }))
        })
        .await
    }

    async fn create_consensus_node_record_status(
        &self,
        request: Request<CreateConsensusNodeRecordStatusRequest>,
    ) -> Result<Response<CreateConsensusNodeRecordStatusResponse>, Status> {
        observe(SERVICE, "CreateConsensusNodeRecordStatus", async {
            self.check_auth(&request)?;
            let Some(s) = request.get_ref().status.as_ref() else {
                return Err(Status::invalid_argument("status is required"));
            };
            let st = consensus_status(s);
            let res = self
                .client
                .insert_node_record_consensus(std::slice::from_ref(&st))
                .await;
            let result = if res.is_ok() { "success" } else { "error" };
            METRICS
                .consensus_statuses
                .with_label_values(&["unknown", result, &st.network_id, &hex0x(&st.fork_digest)])
                .inc();
            res.map_err(|e| internal("failed to insert node record consensus", e))?;
            self.client
                .update_node_record_connected(&st.enr, Some((!s.cgc.is_empty()).then(|| s.cgc.clone())))
                .await
                .map_err(|e| internal("failed to update node record", e))?;
            Ok(Response::new(CreateConsensusNodeRecordStatusResponse {}))
        })
        .await
    }

    async fn create_consensus_node_record_statuses(
        &self,
        request: Request<CreateConsensusNodeRecordStatusesRequest>,
    ) -> Result<Response<CreateConsensusNodeRecordStatusesResponse>, Status> {
        observe(SERVICE, "CreateConsensusNodeRecordStatuses", async {
            self.check_auth(&request)?;
            let statuses = &request.get_ref().statuses;
            let records: Vec<ConsensusStatus> = statuses.iter().map(consensus_status).collect();
            if !records.is_empty() {
                self.client
                    .insert_node_record_consensus(&records)
                    .await
                    .map_err(|e| internal("failed to bulk insert node record consensus", e))?;
                for r in &records {
                    METRICS
                        .consensus_statuses
                        .with_label_values(&["unknown", "success", &r.network_id, &hex0x(&r.fork_digest)])
                        .inc();
                }
                for s in statuses {
                    self.client
                        .update_node_record_connected(
                            &s.node_record,
                            Some((!s.cgc.is_empty()).then(|| s.cgc.clone())),
                        )
                        .await
                        .map_err(|e| internal("failed to update node record", e))?;
                }
            }
            Ok(Response::new(CreateConsensusNodeRecordStatusesResponse {}))
        })
        .await
    }

    async fn coordinate_consensus_node_records(
        &self,
        request: Request<CoordinateConsensusNodeRecordsRequest>,
    ) -> Result<Response<CoordinateConsensusNodeRecordsResponse>, Status> {
        observe(SERVICE, "CoordinateConsensusNodeRecords", async {
            self.check_auth(&request)?;
            let req = request.get_ref();
            let node_records = self
                .coordinate(
                    &req.client_id,
                    &req.node_records,
                    req.limit,
                    |r| r.connection_attempts < 100,
                    async |ignored, limit| {
                        self.client
                            .list_available_consensus_node_records(&ignored, &req.network_ids, limit)
                            .await
                    },
                    "failed to get available consensus node records from db",
                )
                .await?;
            Ok(Response::new(CoordinateConsensusNodeRecordsResponse {
                node_records,
                retry_delay: 5,
            }))
        })
        .await
    }

    async fn get_discovery_node_record(
        &self,
        request: Request<GetDiscoveryNodeRecordRequest>,
    ) -> Result<Response<GetDiscoveryNodeRecordResponse>, Status> {
        observe(SERVICE, "GetDiscoveryNodeRecord", async {
            self.check_auth(&request)?;
            let req = request.get_ref();
            let records = self
                .client
                .list_node_record_executions(&req.network_ids, &req.fork_id_hashes)
                .await;
            let node_record = Self::random_record(records, "failed to get discovery node records from db")?;
            Ok(Response::new(GetDiscoveryNodeRecordResponse { node_record }))
        })
        .await
    }

    async fn get_discovery_execution_node_record(
        &self,
        request: Request<GetDiscoveryExecutionNodeRecordRequest>,
    ) -> Result<Response<GetDiscoveryExecutionNodeRecordResponse>, Status> {
        observe(SERVICE, "GetDiscoveryExecutionNodeRecord", async {
            self.check_auth(&request)?;
            let req = request.get_ref();
            let records = self
                .client
                .list_node_record_executions(&req.network_ids, &req.fork_id_hashes)
                .await;
            let node_record = Self::random_record(records, "failed to get discovery node records from db")?;
            Ok(Response::new(GetDiscoveryExecutionNodeRecordResponse {
                node_record,
            }))
        })
        .await
    }

    async fn get_discovery_consensus_node_record(
        &self,
        request: Request<GetDiscoveryConsensusNodeRecordRequest>,
    ) -> Result<Response<GetDiscoveryConsensusNodeRecordResponse>, Status> {
        observe(SERVICE, "GetDiscoveryConsensusNodeRecord", async {
            self.check_auth(&request)?;
            let req = request.get_ref();
            let records = self
                .client
                .list_node_record_consensus(&req.network_ids, &req.fork_digests)
                .await;
            let node_record = Self::random_record(records, "failed to list node record consensus from db")?;
            Ok(Response::new(GetDiscoveryConsensusNodeRecordResponse {
                node_record,
            }))
        })
        .await
    }

    async fn get_cannon_location(
        &self,
        request: Request<GetCannonLocationRequest>,
    ) -> Result<Response<GetCannonLocationResponse>, Status> {
        observe(SERVICE, "GetCannonLocation", async {
            self.check_auth(&request)?;
            let req = request.get_ref();
            let typ = enum_name(
                CannonType::try_from(req.r#type).ok().map(|t| t.as_str_name()),
                req.r#type,
            );
            let value = self
                .client
                .get_cannon_location(&req.network_id, &typ)
                .await
                .map_err(|e| internal("failed to get cannon location from db", e))?;
            let Some(value) = value else {
                return Ok(Response::new(GetCannonLocationResponse { location: None }));
            };
            let location = unmarshal_cannon(&req.network_id, &typ, &value)
                .map_err(|e| internal("failed to unmarshal cannon location", e))?;
            Ok(Response::new(GetCannonLocationResponse {
                location: Some(location),
            }))
        })
        .await
    }

    async fn upsert_cannon_location(
        &self,
        request: Request<UpsertCannonLocationRequest>,
    ) -> Result<Response<UpsertCannonLocationResponse>, Status> {
        observe(SERVICE, "UpsertCannonLocation", async {
            self.check_auth(&request)?;
            let loc = request.get_ref().location.clone().unwrap_or_default();
            let (typ, value) = marshal_cannon(&loc)
                .map_err(|e| Status::invalid_argument(format!("failed to marshal cannon location: {e}")))?;
            self.client
                .upsert_cannon_location(&loc.network_id, &typ, &value)
                .await
                .map_err(|e| internal("failed to upsert cannon location to db", e))?;
            Ok(Response::new(UpsertCannonLocationResponse {}))
        })
        .await
    }

    async fn get_relay_monitor_location(
        &self,
        request: Request<GetRelayMonitorLocationRequest>,
    ) -> Result<Response<GetRelayMonitorLocationResponse>, Status> {
        observe(SERVICE, "GetRelayMonitorLocation", async {
            self.check_auth(&request)?;
            let req = request.get_ref();
            let typ = enum_name(
                RelayMonitorType::try_from(req.r#type)
                    .ok()
                    .map(|t| t.as_str_name()),
                req.r#type,
            );
            let value = self
                .client
                .get_relay_monitor_location(
                    &req.meta_network_name,
                    &req.meta_client_name,
                    &typ,
                    &req.relay_name,
                )
                .await
                .map_err(|e| internal("failed to get relay monitor location from db", e))?;
            let Some(value) = value else {
                return Ok(Response::new(GetRelayMonitorLocationResponse { location: None }));
            };
            let location = unmarshal_relay(req, &typ, &value)
                .map_err(|e| internal("failed to unmarshal relay monitor location", e))?;
            Ok(Response::new(GetRelayMonitorLocationResponse {
                location: Some(location),
            }))
        })
        .await
    }

    async fn upsert_relay_monitor_location(
        &self,
        request: Request<UpsertRelayMonitorLocationRequest>,
    ) -> Result<Response<UpsertRelayMonitorLocationResponse>, Status> {
        observe(SERVICE, "UpsertRelayMonitorLocation", async {
            self.check_auth(&request)?;
            let loc = request.get_ref().location.clone().unwrap_or_default();
            let (typ, value) = marshal_relay(&loc).map_err(|e| {
                Status::invalid_argument(format!("failed to marshal relay monitor location: {e}"))
            })?;
            self.client
                .upsert_relay_monitor_location(
                    &loc.meta_network_name,
                    &loc.meta_client_name,
                    &typ,
                    &loc.relay_name,
                    &value,
                )
                .await
                .map_err(|e| internal("failed to upsert relay monitor location to db", e))?;
            Ok(Response::new(UpsertRelayMonitorLocationResponse {}))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use xatu_proto::xatu::CannonLocationEthV2BeaconBlockVoluntaryExit;

    use super::*;

    #[test]
    fn cannon_location_round_trips_through_json_value() {
        let loc = CannonLocation {
            network_id: "1".into(),
            r#type: CannonType::BeaconApiEthV2BeaconBlockVoluntaryExit as i32,
            data: Some(cannon_location::Data::EthV2BeaconBlockVoluntaryExit(
                CannonLocationEthV2BeaconBlockVoluntaryExit::default(),
            )),
        };
        let (typ, value) = marshal_cannon(&loc).unwrap();
        assert_eq!(typ, "BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT");
        assert_eq!(unmarshal_cannon("1", &typ, &value).unwrap(), loc);
    }

    #[test]
    fn limits_default_and_cap() {
        assert_eq!(clamp_limit(0, 10), 90);
        assert_eq!(clamp_limit(5000, 0), 1000);
    }
}
