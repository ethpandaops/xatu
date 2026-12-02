use std::{collections::HashMap, time::Duration};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Deserializer, Serialize};
use xatu_common::{observability::TracingConfig, output};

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
    pub coordinator: CoordinatorConfig,
    pub outputs: Vec<output::Config>,
    pub labels: HashMap<String, String>,
    #[serde(rename = "ntpServer")]
    pub ntp_server: String,
    #[serde(with = "xatu_common::duration")]
    pub capture_delay: Duration,
    pub tracing: TracingConfig,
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
            coordinator: CoordinatorConfig::default(),
            outputs: Vec::new(),
            labels: HashMap::new(),
            ntp_server: "time.google.com".into(),
            capture_delay: Duration::from_secs(180),
            tracing: TracingConfig::default(),
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            bail!("name is required");
        }
        self.ethereum.validate()?;
        self.coordinator.validate()?;
        for out in &self.outputs {
            if out.sink_type == "unknown" {
                bail!("output {}: sink type is required", out.name);
            }
        }
        self.tracing
            .validate()
            .map_err(|e| anyhow!("invalid tracing config: {e}"))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EthereumConfig {
    pub override_network_name: String,
    pub blob_transaction_batch_size: i64,
    pub transaction_batch_size: i64,
    pub blob_announcements_enabled: bool,
    #[serde(rename = "bootstrapRpcUrl")]
    pub bootstrap_rpc_url: String,
    pub private_key: String,
}

impl Default for EthereumConfig {
    fn default() -> Self {
        Self {
            override_network_name: String::new(),
            blob_transaction_batch_size: 1,
            transaction_batch_size: 10,
            blob_announcements_enabled: false,
            bootstrap_rpc_url: String::new(),
            private_key: String::new(),
        }
    }
}

impl EthereumConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.private_key.is_empty() {
            parse_private_key(&self.private_key).map_err(|e| anyhow!("invalid privateKey: {e}"))?;
        }
        Ok(())
    }

    pub(crate) fn blob_batch_size(&self) -> usize {
        usize::try_from(self.blob_transaction_batch_size)
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or(1)
    }

    pub(crate) fn tx_batch_size(&self) -> usize {
        usize::try_from(self.transaction_batch_size)
            .ok()
            .filter(|n| *n > 0)
            .unwrap_or(10)
    }
}

pub(crate) fn parse_private_key(key: &str) -> Result<secp256k1::SecretKey> {
    let key = key.strip_prefix("0x").unwrap_or(key);
    let bytes = hex::decode(key).map_err(|e| match e {
        hex::FromHexError::InvalidHexCharacter { c, .. } => {
            anyhow!("invalid hex character {c:?} in private key")
        }
        _ => anyhow!("invalid hex data for private key"),
    })?;
    let bytes: [u8; 32] = bytes
        .try_into()
        .map_err(|_| anyhow!("invalid length, need 256 bits"))?;
    if bytes == [0; 32] {
        bail!("invalid private key, zero or negative");
    }
    secp256k1::SecretKey::from_secret_bytes(bytes).map_err(|_| anyhow!("invalid private key, >=N"))
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct CoordinatorConfig {
    #[serde(rename = "type")]
    pub coordinator_type: String,
    pub config: Option<serde_yaml::Value>,
}

impl CoordinatorConfig {
    pub fn validate(&self) -> Result<()> {
        if self.coordinator_type == "unknown" {
            bail!("coordinator type is required");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StaticConfig {
    #[serde(with = "xatu_common::duration")]
    pub retry_interval: Duration,
    pub max_concurrent_peers: i64,
    pub node_records: Vec<String>,
}

impl Default for StaticConfig {
    fn default() -> Self {
        Self {
            retry_interval: Duration::from_secs(60),
            max_concurrent_peers: 0,
            node_records: Vec::new(),
        }
    }
}

impl StaticConfig {
    pub fn validate(&self) -> Result<()> {
        if self.node_records.is_empty() {
            bail!("nodeRecords is required");
        }
        if self.max_concurrent_peers < 0 {
            bail!("maxConcurrentPeers cannot be negative");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct XatuCoordinatorConfig {
    pub address: String,
    pub headers: HashMap<String, String>,
    pub tls: bool,
    pub network_ids: Vec<u64>,
    #[serde(rename = "forkIdHashes", deserialize_with = "fork_id_hashes")]
    pub fork_id_hashes: Vec<String>,
    pub capabilities: Vec<String>,
    pub max_peers: u32,
    pub network_config: Option<NetworkConfig>,
    #[serde(skip)]
    pub enodes: Vec<String>,
}

impl Default for XatuCoordinatorConfig {
    fn default() -> Self {
        Self {
            address: String::new(),
            headers: HashMap::new(),
            tls: false,
            network_ids: Vec::new(),
            fork_id_hashes: Vec::new(),
            capabilities: Vec::new(),
            max_peers: 100,
            network_config: None,
            enodes: Vec::new(),
        }
    }
}

impl XatuCoordinatorConfig {
    pub fn validate(&self) -> Result<()> {
        if self.address.is_empty() {
            bail!("address is required");
        }
        if self.network_ids.is_empty() && self.network_config.is_none() {
            bail!("networkIds is required (or provide networkConfig)");
        }
        if let Some(nc) = &self.network_config
            && nc.url.is_empty()
        {
            bail!("url is required");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkConfig {
    pub url: String,
}

fn fork_id_hashes<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    let values: Option<Vec<serde_yaml::Value>> = Option::deserialize(d)?;
    values
        .unwrap_or_default()
        .into_iter()
        .map(|v| match v {
            serde_yaml::Value::String(s) => Ok(s),
            serde_yaml::Value::Number(n) => n
                .as_u64()
                .map(|n| format!("0x{n:08x}"))
                .ok_or_else(|| serde::de::Error::custom("invalid forkIdHash")),
            _ => Err(serde::de::Error::custom("invalid forkIdHash")),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses() {
        let raw = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../example_mimicry.yaml"
        ))
        .unwrap_or_default();
        let cfg: Config = serde_yaml::from_str(&raw).unwrap_or_default();
        assert_eq!(cfg.name, "example-instance");
        assert_eq!(cfg.capture_delay, Duration::from_secs(180));
        assert_eq!(cfg.coordinator.coordinator_type, "static");
        let st: StaticConfig = output::decode(&cfg.coordinator.config).unwrap_or_default();
        assert_eq!(st.node_records.len(), 2);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn fork_id_hash_accepts_hex_scalars() {
        let cfg: XatuCoordinatorConfig =
            serde_yaml::from_str("address: a\nnetworkIds: [1]\nforkIdHashes: [0xf0afd0e3, \"0x01020304\"]\n")
                .unwrap_or_default();
        assert_eq!(cfg.fork_id_hashes, vec!["0xf0afd0e3", "0x01020304"]);
        assert_eq!(cfg.max_peers, 100);
    }

    #[test]
    fn static_config_rejects_negative_concurrency() {
        let cfg = StaticConfig {
            node_records: vec!["enr:test".into()],
            max_concurrent_peers: -1,
            ..StaticConfig::default()
        };
        assert!(
            cfg.validate()
                .is_err_and(|e| e.to_string().contains("maxConcurrentPeers"))
        );
    }
}
