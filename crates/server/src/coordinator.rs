use std::{
    sync::{Arc, LazyLock},
    time::Duration,
};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use prometheus::CounterVec;
use rand::Rng;
use serde::{Deserialize, Serialize};
use tonic::{Request, Response, Status};
use xatu_common::{
    bytes::hex0x,
    processor::{BatchItemProcessor, ItemExporter, Options, ShippingMethod},
};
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
    persistence::{Activity, Client, ExecutionStatus, NodeRecord},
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

fn enum_name(name: Option<&str>, value: i32) -> String {
    name.map_or_else(|| value.to_string(), str::to_string)
}

fn json(v: &impl Serialize) -> Result<String> {
    serde_json::to_string(v).map_err(|e| anyhow!("failed to marshal location: {e}"))
}

fn marshal(
    typ: String,
    json_names: &[&str],
    data: Option<(&str, impl Serialize)>,
    missing: &str,
) -> Result<(String, String)> {
    if !json_names.contains(&typ.as_str()) {
        bail!("unknown type: {typ}");
    }
    let value = match data {
        Some((name, v)) if name == typ => json(&v)?,
        _ => missing.to_string(),
    };
    Ok((typ, value))
}

fn parse<'a, T>(
    typ: &str,
    value: &'a str,
    deserialize: impl FnOnce(
        &mut serde_json::Deserializer<serde_json::de::StrRead<'a>>,
    ) -> Option<serde_json::Result<T>>,
) -> Result<T> {
    let mut de = serde_json::Deserializer::from_str(value);
    deserialize(&mut de)
        .ok_or_else(|| anyhow!("unknown type: {typ}"))?
        .and_then(|v| de.end().map(|()| v))
        .map_err(|e| anyhow!("failed to unmarshal location: {e}"))
}

fn marshal_cannon(msg: &CannonLocation) -> Result<(String, String)> {
    marshal(
        enum_name(
            CannonType::try_from(msg.r#type).ok().map(|t| t.as_str_name()),
            msg.r#type,
        ),
        cannon_location::Data::JSON_NAMES,
        msg.data.as_ref().map(|d| (d.json_name(), d.value())),
        "{}",
    )
}

fn unmarshal_cannon(network_id: &str, typ: &str, value: &str) -> Result<CannonLocation> {
    let data = parse(typ, value, |de| cannon_location::Data::deserialize_value(typ, de))?;
    Ok(CannonLocation {
        network_id: network_id.to_string(),
        r#type: CannonType::from_str_name(typ).map_or(0, |t| t as i32),
        data: Some(data),
    })
}

fn marshal_relay(msg: &RelayMonitorLocation) -> Result<(String, String)> {
    marshal(
        enum_name(
            RelayMonitorType::try_from(msg.r#type)
                .ok()
                .map(|t| t.as_str_name()),
            msg.r#type,
        ),
        relay_monitor_location::Data::JSON_NAMES,
        msg.data.as_ref().map(|d| (d.json_name(), d.value())),
        "",
    )
}

fn unmarshal_relay(
    req: &GetRelayMonitorLocationRequest,
    typ: &str,
    value: &str,
) -> Result<RelayMonitorLocation> {
    let data = parse(typ, value, |de| {
        relay_monitor_location::Data::deserialize_value(typ, de)
    })?;
    Ok(RelayMonitorLocation {
        meta_network_name: req.meta_network_name.clone(),
        meta_client_name: req.meta_client_name.clone(),
        relay_name: req.relay_name.clone(),
        r#type: RelayMonitorType::from_str_name(typ).map_or(0, |t| t as i32),
        data: Some(data),
    })
}

fn internal(context: &str, e: impl std::fmt::Display) -> Status {
    Status::internal(format!("{context}: {e}"))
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

    async fn rpc<Req, Res>(
        &self,
        method: &str,
        request: Request<Req>,
        handle: impl AsyncFnOnce(Req) -> Result<Res, Status>,
    ) -> Result<Response<Res>, Status> {
        observe(SERVICE, method, async {
            self.check_auth(&request)?;
            handle(request.into_inner()).await.map(Response::new)
        })
        .await
    }

    async fn stalled(&self, consensus: bool, page_size: i32, context: &str) -> Result<Vec<String>, Status> {
        let size = match page_size {
            0 => 100,
            s => s.min(1000),
        };
        self.client
            .checkout_stalled_node_records(consensus, i64::from(size))
            .await
            .map_err(|e| internal(context, e))
    }

    async fn discovery_execution(
        &self,
        network_ids: &[u64],
        fork_id_hashes: &[Vec<u8>],
    ) -> Result<String, Status> {
        let records = self
            .client
            .list_node_record_executions(network_ids, fork_id_hashes)
            .await;
        Self::random_record(records, "failed to get discovery node records from db")
    }

    async fn connected(&self, s: &ConsensusNodeStatus) -> Result<(), Status> {
        self.client
            .update_node_record_connected(&s.node_record, Some((!s.cgc.is_empty()).then(|| s.cgc.clone())))
            .await
            .map_err(|e| internal("failed to update node record", e))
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
        self.rpc("CreateNodeRecords", request, async |req| {
            for record in &req.node_records {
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
            Ok(CreateNodeRecordsResponse {})
        })
        .await
    }

    async fn list_stalled_execution_node_records(
        &self,
        request: Request<ListStalledExecutionNodeRecordsRequest>,
    ) -> Result<Response<ListStalledExecutionNodeRecordsResponse>, Status> {
        self.rpc("ListStalledExecutionNodeRecords", request, async |req| {
            let node_records = self
                .stalled(
                    false,
                    req.page_size,
                    "failed to get stalled execution node records from db",
                )
                .await?;
            Ok(ListStalledExecutionNodeRecordsResponse { node_records })
        })
        .await
    }

    #[allow(deprecated, reason = "total_difficulty is still persisted")]
    async fn create_execution_node_record_status(
        &self,
        request: Request<CreateExecutionNodeRecordStatusRequest>,
    ) -> Result<Response<CreateExecutionNodeRecordStatusResponse>, Status> {
        self.rpc("CreateExecutionNodeRecordStatus", request, async |req| {
            let Some(s) = req.status.as_ref() else {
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
            Ok(CreateExecutionNodeRecordStatusResponse {})
        })
        .await
    }

    async fn coordinate_execution_node_records(
        &self,
        request: Request<CoordinateExecutionNodeRecordsRequest>,
    ) -> Result<Response<CoordinateExecutionNodeRecordsResponse>, Status> {
        self.rpc("CoordinateExecutionNodeRecords", request, async |req| {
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
            Ok(CoordinateExecutionNodeRecordsResponse {
                node_records,
                retry_delay: 5,
            })
        })
        .await
    }

    async fn list_stalled_consensus_node_records(
        &self,
        request: Request<ListStalledConsensusNodeRecordsRequest>,
    ) -> Result<Response<ListStalledConsensusNodeRecordsResponse>, Status> {
        self.rpc("ListStalledConsensusNodeRecords", request, async |req| {
            let node_records = self
                .stalled(
                    true,
                    req.page_size,
                    "failed to get stalled consensus node records from db",
                )
                .await?;
            Ok(ListStalledConsensusNodeRecordsResponse { node_records })
        })
        .await
    }

    async fn create_consensus_node_record_status(
        &self,
        request: Request<CreateConsensusNodeRecordStatusRequest>,
    ) -> Result<Response<CreateConsensusNodeRecordStatusResponse>, Status> {
        self.rpc("CreateConsensusNodeRecordStatus", request, async |req| {
            let Some(s) = req.status.as_ref() else {
                return Err(Status::invalid_argument("status is required"));
            };
            let res = self
                .client
                .insert_node_record_consensus(std::slice::from_ref(s))
                .await;
            let result = if res.is_ok() { "success" } else { "error" };
            METRICS
                .consensus_statuses
                .with_label_values(&[
                    "unknown",
                    result,
                    &s.network_id.to_string(),
                    &hex0x(&s.fork_digest),
                ])
                .inc();
            res.map_err(|e| internal("failed to insert node record consensus", e))?;
            self.connected(s).await?;
            Ok(CreateConsensusNodeRecordStatusResponse {})
        })
        .await
    }

    async fn create_consensus_node_record_statuses(
        &self,
        request: Request<CreateConsensusNodeRecordStatusesRequest>,
    ) -> Result<Response<CreateConsensusNodeRecordStatusesResponse>, Status> {
        self.rpc("CreateConsensusNodeRecordStatuses", request, async |req| {
            let statuses = &req.statuses;
            if !statuses.is_empty() {
                self.client
                    .insert_node_record_consensus(statuses)
                    .await
                    .map_err(|e| internal("failed to bulk insert node record consensus", e))?;
                for s in statuses {
                    METRICS
                        .consensus_statuses
                        .with_label_values(&[
                            "unknown",
                            "success",
                            &s.network_id.to_string(),
                            &hex0x(&s.fork_digest),
                        ])
                        .inc();
                }
                for s in statuses {
                    self.connected(s).await?;
                }
            }
            Ok(CreateConsensusNodeRecordStatusesResponse {})
        })
        .await
    }

    async fn coordinate_consensus_node_records(
        &self,
        request: Request<CoordinateConsensusNodeRecordsRequest>,
    ) -> Result<Response<CoordinateConsensusNodeRecordsResponse>, Status> {
        self.rpc("CoordinateConsensusNodeRecords", request, async |req| {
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
            Ok(CoordinateConsensusNodeRecordsResponse {
                node_records,
                retry_delay: 5,
            })
        })
        .await
    }

    async fn get_discovery_node_record(
        &self,
        request: Request<GetDiscoveryNodeRecordRequest>,
    ) -> Result<Response<GetDiscoveryNodeRecordResponse>, Status> {
        self.rpc("GetDiscoveryNodeRecord", request, async |req| {
            let node_record = self
                .discovery_execution(&req.network_ids, &req.fork_id_hashes)
                .await?;
            Ok(GetDiscoveryNodeRecordResponse { node_record })
        })
        .await
    }

    async fn get_discovery_execution_node_record(
        &self,
        request: Request<GetDiscoveryExecutionNodeRecordRequest>,
    ) -> Result<Response<GetDiscoveryExecutionNodeRecordResponse>, Status> {
        self.rpc("GetDiscoveryExecutionNodeRecord", request, async |req| {
            let node_record = self
                .discovery_execution(&req.network_ids, &req.fork_id_hashes)
                .await?;
            Ok(GetDiscoveryExecutionNodeRecordResponse { node_record })
        })
        .await
    }

    async fn get_discovery_consensus_node_record(
        &self,
        request: Request<GetDiscoveryConsensusNodeRecordRequest>,
    ) -> Result<Response<GetDiscoveryConsensusNodeRecordResponse>, Status> {
        self.rpc("GetDiscoveryConsensusNodeRecord", request, async |req| {
            let records = self
                .client
                .list_node_record_consensus(&req.network_ids, &req.fork_digests)
                .await;
            let node_record = Self::random_record(records, "failed to list node record consensus from db")?;
            Ok(GetDiscoveryConsensusNodeRecordResponse { node_record })
        })
        .await
    }

    async fn get_cannon_location(
        &self,
        request: Request<GetCannonLocationRequest>,
    ) -> Result<Response<GetCannonLocationResponse>, Status> {
        self.rpc("GetCannonLocation", request, async |req| {
            let typ = enum_name(
                CannonType::try_from(req.r#type).ok().map(|t| t.as_str_name()),
                req.r#type,
            );
            let value = self
                .client
                .get_cannon_location(&req.network_id, &typ)
                .await
                .map_err(|e| internal("failed to get cannon location from db", e))?;
            let location = value
                .map(|value| unmarshal_cannon(&req.network_id, &typ, &value))
                .transpose()
                .map_err(|e| internal("failed to unmarshal cannon location", e))?;
            Ok(GetCannonLocationResponse { location })
        })
        .await
    }

    async fn upsert_cannon_location(
        &self,
        request: Request<UpsertCannonLocationRequest>,
    ) -> Result<Response<UpsertCannonLocationResponse>, Status> {
        self.rpc("UpsertCannonLocation", request, async |req| {
            let loc = req.location.unwrap_or_default();
            let (typ, value) = marshal_cannon(&loc)
                .map_err(|e| Status::invalid_argument(format!("failed to marshal cannon location: {e}")))?;
            self.client
                .upsert_cannon_location(&loc.network_id, &typ, &value)
                .await
                .map_err(|e| internal("failed to upsert cannon location to db", e))?;
            Ok(UpsertCannonLocationResponse {})
        })
        .await
    }

    async fn get_relay_monitor_location(
        &self,
        request: Request<GetRelayMonitorLocationRequest>,
    ) -> Result<Response<GetRelayMonitorLocationResponse>, Status> {
        self.rpc("GetRelayMonitorLocation", request, async |req| {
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
            let location = value
                .map(|value| unmarshal_relay(&req, &typ, &value))
                .transpose()
                .map_err(|e| internal("failed to unmarshal relay monitor location", e))?;
            Ok(GetRelayMonitorLocationResponse { location })
        })
        .await
    }

    async fn upsert_relay_monitor_location(
        &self,
        request: Request<UpsertRelayMonitorLocationRequest>,
    ) -> Result<Response<UpsertRelayMonitorLocationResponse>, Status> {
        self.rpc("UpsertRelayMonitorLocation", request, async |req| {
            let loc = req.location.unwrap_or_default();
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
            Ok(UpsertRelayMonitorLocationResponse {})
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
