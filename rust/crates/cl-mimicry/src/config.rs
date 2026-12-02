use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Deserializer, Serialize};

use crate::input::InputConfig;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    #[serde(rename = "logging")]
    pub logging_level: String,
    pub metrics_addr: String,
    pub pprof_addr: Option<String>,
    pub probe_addr: Option<String>,
    pub name: String,
    pub ethereum: EthereumConfig,
    pub outputs: Vec<xatu_common::output::Config>,
    pub labels: HashMap<String, String>,
    pub ntp_server: String,
    pub events: EventConfig,
    pub sharding: ShardingConfig,
    pub tracing: xatu_common::observability::TracingConfig,
    pub input: InputConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            logging_level: "info".into(),
            metrics_addr: ":9090".into(),
            pprof_addr: None,
            probe_addr: None,
            name: String::new(),
            ethereum: EthereumConfig::default(),
            outputs: Vec::new(),
            labels: HashMap::new(),
            ntp_server: "time.google.com".into(),
            events: EventConfig::default(),
            sharding: ShardingConfig::default(),
            tracing: xatu_common::observability::TracingConfig::default(),
            input: InputConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EthereumConfig {
    pub network: String,
    pub devnet: DevnetOptions,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DevnetOptions {
    pub config_url: String,
    pub bootnodes_url: String,
    pub deposit_contract_block_url: String,
    pub genesis_ssz_url: String,
}

impl EthereumConfig {
    fn validate(&self) -> Result<()> {
        if self.network.is_empty() {
            bail!("ethereum.network is required");
        }
        if self.network != "devnet" {
            return Ok(());
        }
        if self.devnet.config_url.is_empty() {
            bail!("ethereum.network.devnet.configUrl is required");
        }
        if self.devnet.bootnodes_url.is_empty() {
            bail!("ethereum.network.devnet.bootnodesUrl is required");
        }
        if self.devnet.deposit_contract_block_url.is_empty() {
            bail!("ethereum.network.devnet.depositContractBlockUrl is required");
        }
        if self.devnet.genesis_ssz_url.is_empty() {
            bail!("ethereum.network.devnet.genesisSszUrl is required");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
#[expect(clippy::struct_excessive_bools, reason = "mirrors the Go EventConfig")]
pub struct EventConfig {
    pub recv_rpc_enabled: bool,
    pub send_rpc_enabled: bool,
    pub drop_rpc_enabled: bool,
    pub rpc_meta_control_i_have_enabled: bool,
    pub rpc_meta_control_i_want_enabled: bool,
    pub rpc_meta_control_i_dont_want_enabled: bool,
    pub rpc_meta_control_graft_enabled: bool,
    pub rpc_meta_control_prune_enabled: bool,
    pub rpc_meta_subscription_enabled: bool,
    pub rpc_meta_message_enabled: bool,
    pub connected_enabled: bool,
    pub disconnected_enabled: bool,
    pub identify_enabled: bool,
    pub synthetic_heartbeat_enabled: bool,
    pub join_enabled: bool,
    pub leave_enabled: bool,
    pub graft_enabled: bool,
    pub prune_enabled: bool,
    pub publish_message_enabled: bool,
    pub reject_message_enabled: bool,
    pub duplicate_message_enabled: bool,
    pub deliver_message_enabled: bool,
    pub handle_metadata_enabled: bool,
    pub handle_status_enabled: bool,
    pub goodbye_enabled: bool,
    pub custody_probe_enabled: bool,
    pub gossip_sub_beacon_block_enabled: bool,
    pub gossip_sub_attestation_enabled: bool,
    pub gossip_sub_aggregate_and_proof_enabled: bool,
    pub gossip_sub_blob_sidecar_enabled: bool,
    pub gossip_sub_data_column_sidecar_enabled: bool,
    pub gossip_sub_message_payload_enabled: bool,
    #[serde(rename = "engineApiNewPayloadEnabled")]
    pub engine_api_new_payload_enabled: bool,
    #[serde(rename = "engineApiGetBlobsEnabled")]
    pub engine_api_get_blobs_enabled: bool,
    pub gossip_sub_execution_payload_envelope_enabled: bool,
    pub gossip_sub_execution_payload_bid_enabled: bool,
    pub gossip_sub_payload_attestation_message_enabled: bool,
    pub gossip_sub_proposer_preferences_enabled: bool,
    pub beacon_synthetic_payload_status_resolved_enabled: bool,
    pub beacon_synthetic_builder_pending_payment_settlement_enabled: bool,
    pub beacon_synthetic_payload_attestation_processed_enabled: bool,
    pub gossip_sub_partial_data_column_enabled: bool,
    pub gossip_sub_partial_data_column_outcome_enabled: bool,
    pub data_column_completed_enabled: bool,
}

impl Default for EventConfig {
    fn default() -> Self {
        Self {
            recv_rpc_enabled: false,
            send_rpc_enabled: false,
            drop_rpc_enabled: false,
            rpc_meta_control_i_have_enabled: false,
            rpc_meta_control_i_want_enabled: false,
            rpc_meta_control_i_dont_want_enabled: false,
            rpc_meta_control_graft_enabled: false,
            rpc_meta_control_prune_enabled: false,
            rpc_meta_subscription_enabled: false,
            rpc_meta_message_enabled: false,
            connected_enabled: true,
            disconnected_enabled: true,
            identify_enabled: true,
            synthetic_heartbeat_enabled: true,
            join_enabled: true,
            leave_enabled: false,
            graft_enabled: false,
            prune_enabled: false,
            publish_message_enabled: false,
            reject_message_enabled: false,
            duplicate_message_enabled: false,
            deliver_message_enabled: false,
            handle_metadata_enabled: true,
            handle_status_enabled: true,
            goodbye_enabled: true,
            custody_probe_enabled: true,
            gossip_sub_beacon_block_enabled: true,
            gossip_sub_attestation_enabled: true,
            gossip_sub_aggregate_and_proof_enabled: true,
            gossip_sub_blob_sidecar_enabled: true,
            gossip_sub_data_column_sidecar_enabled: true,
            gossip_sub_message_payload_enabled: false,
            engine_api_new_payload_enabled: false,
            engine_api_get_blobs_enabled: false,
            gossip_sub_execution_payload_envelope_enabled: true,
            gossip_sub_execution_payload_bid_enabled: true,
            gossip_sub_payload_attestation_message_enabled: true,
            gossip_sub_proposer_preferences_enabled: true,
            beacon_synthetic_payload_status_resolved_enabled: true,
            beacon_synthetic_builder_pending_payment_settlement_enabled: true,
            beacon_synthetic_payload_attestation_processed_enabled: true,
            gossip_sub_partial_data_column_enabled: false,
            gossip_sub_partial_data_column_outcome_enabled: false,
            data_column_completed_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShardingConfig {
    pub topics: Option<HashMap<String, TopicShardingConfig>>,
    pub no_sharding_key_events: Option<NoShardingKeyConfig>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct NoShardingKeyConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TopicShardingConfig {
    pub total_shards: u64,
    pub active_shards: Vec<u64>,
}

impl TopicShardingConfig {
    pub fn validate(&self, pattern: &str) -> Result<()> {
        if self.total_shards == 0 {
            bail!("totalShards must be greater than 0 for pattern '{pattern}'");
        }
        if self.active_shards.is_empty() {
            bail!("activeShards cannot be empty for pattern '{pattern}'");
        }
        for shard in &self.active_shards {
            if *shard >= self.total_shards {
                bail!(
                    "active shard {shard} is out of range (0-{}) for pattern '{pattern}'",
                    self.total_shards - 1
                );
            }
        }
        Ok(())
    }

    pub fn sampling_rate(&self) -> f64 {
        self.active_shards.len() as f64 / self.total_shards as f64
    }

    pub fn is_firehose(&self) -> bool {
        self.active_shards.len() as u64 == self.total_shards
    }
}

impl<'de> Deserialize<'de> for TopicShardingConfig {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct Raw {
            total_shards: u64,
            active_shards: Vec<serde_yaml::Value>,
        }
        let raw = Raw::deserialize(d)?;
        let active_shards = parse_active_shards(&raw.active_shards).map_err(serde::de::Error::custom)?;
        Ok(Self {
            total_shards: raw.total_shards,
            active_shards,
        })
    }
}

fn parse_active_shards(items: &[serde_yaml::Value]) -> Result<Vec<u64>> {
    let mut seen = BTreeSet::new();
    for item in items {
        match item {
            serde_yaml::Value::Number(n) => {
                let shard = if let Some(v) = n.as_u64() {
                    v
                } else if let Some(v) = n.as_i64() {
                    v as u64
                } else {
                    n.as_f64().unwrap_or_default() as u64
                };
                seen.insert(shard);
            }
            serde_yaml::Value::String(v) => {
                if v.contains('-') {
                    let parts: Vec<&str> = v.split('-').collect();
                    if parts.len() != 2 {
                        bail!("invalid range format '{v}', expected 'start-end'");
                    }
                    let start: u64 = parts[0]
                        .trim()
                        .parse()
                        .map_err(|e| anyhow!("invalid range start '{}': {e}", parts[0]))?;
                    let end: u64 = parts[1]
                        .trim()
                        .parse()
                        .map_err(|e| anyhow!("invalid range end '{}': {e}", parts[1]))?;
                    if start > end {
                        bail!("invalid range '{v}': start ({start}) is greater than end ({end})");
                    }
                    seen.extend(start..=end);
                } else {
                    let shard: u64 = v
                        .parse()
                        .map_err(|e| anyhow!("invalid shard number '{v}': {e}"))?;
                    seen.insert(shard);
                }
            }
            other => bail!("unsupported type for active shard: {other:?}"),
        }
    }
    Ok(seen.into_iter().collect())
}

impl Config {
    pub fn validate(&mut self) -> Result<()> {
        if self.name.is_empty() {
            bail!("name is required");
        }
        self.ethereum
            .validate()
            .map_err(|e| anyhow!("invalid ethereum config: {e}"))?;
        for output in &self.outputs {
            if output.sink_type.is_empty() || output.sink_type == "unknown" {
                bail!("invalid output config {}: sink type is required", output.name);
            }
        }
        let topics = self.sharding.topics.get_or_insert_with(HashMap::new);
        for (pattern, config) in topics.iter() {
            config
                .validate(pattern)
                .map_err(|e| anyhow!("invalid sharding config: {e}"))?;
        }
        if self.sharding.no_sharding_key_events.is_none() {
            self.sharding.no_sharding_key_events = Some(NoShardingKeyConfig { enabled: true });
        }
        self.tracing
            .validate()
            .map_err(|e| anyhow!("invalid tracing config: {e}"))?;
        Ok(())
    }
}

impl ShardingConfig {
    pub fn log_summary(&self) -> String {
        let topics = self.topics.clone().unwrap_or_default();
        if topics.is_empty() {
            return "Sharding disabled (no topic configurations)".into();
        }
        let mut summary = format!("Sharding enabled with {} topic patterns:", topics.len());
        for (pattern, config) in &topics {
            if config.is_firehose() {
                let _ = write!(
                    summary,
                    "\n  - Pattern '{pattern}': FIREHOSE (all {} shards active)",
                    config.total_shards
                );
            } else {
                let _ = write!(
                    summary,
                    "\n  - Pattern '{pattern}': {}/{} shards active ({:.1}%)",
                    config.active_shards.len(),
                    config.total_shards,
                    config.sampling_rate() * 100.0
                );
            }
        }
        if self.no_sharding_key_events.as_ref().is_some_and(|c| c.enabled) {
            summary.push_str("\n  - Events without sharding keys: ENABLED");
        } else {
            summary.push_str("\n  - Events without sharding keys: DISABLED");
        }
        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_active_shard_ranges_and_numbers() {
        let cfg: TopicShardingConfig =
            serde_yaml::from_str("totalShards: 512\nactiveShards: [\"0-3\", 10, \"2\", 1]\n").unwrap();
        assert_eq!(cfg.active_shards, vec![0, 1, 2, 3, 10]);
        assert_eq!(cfg.total_shards, 512);
    }

    #[test]
    fn rejects_inverted_range() {
        let err = serde_yaml::from_str::<TopicShardingConfig>("totalShards: 4\nactiveShards: [\"3-1\"]\n");
        assert!(err.is_err());
    }

    #[test]
    fn event_defaults_follow_go() {
        let cfg: EventConfig = serde_yaml::from_str("recvRpcEnabled: true\n").unwrap();
        assert!(cfg.recv_rpc_enabled);
        assert!(cfg.connected_enabled);
        assert!(!cfg.leave_enabled);
    }
}
