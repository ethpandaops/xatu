use std::{collections::HashMap, time::Duration};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use xatu_common::output;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Config {
    #[serde(rename = "logging", default = "default_logging")]
    pub(crate) logging_level: String,
    #[serde(default = "default_metrics_addr")]
    pub(crate) metrics_addr: String,
    #[serde(default)]
    pub(crate) pprof_addr: Option<String>,
    #[serde(default)]
    pub(crate) p2p: P2pConfig,
    #[serde(default)]
    pub(crate) coordinator: CoordinatorConfig,
    #[serde(default)]
    pub(crate) outputs: Vec<output::Config>,
    #[serde(default)]
    pub(crate) tracing: xatu_common::observability::TracingConfig,
}

fn default_logging() -> String {
    "info".to_string()
}

fn default_metrics_addr() -> String {
    ":9090".to_string()
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct P2pConfig {
    #[serde(rename = "type", default)]
    pub(crate) p2p_type: String,
    #[serde(default)]
    pub(crate) ethereum: Option<EthereumConfig>,
    #[serde(default)]
    pub(crate) config: Option<serde_yaml::Value>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EthereumConfig {
    #[serde(default)]
    pub(crate) beacon_node_address: String,
    #[serde(default)]
    pub(crate) beacon_node_headers: HashMap<String, String>,
    #[serde(default)]
    pub(crate) network_override: String,
}

pub(crate) const COORDINATOR_TYPE_XATU: &str = "xatu";
pub(crate) const COORDINATOR_TYPE_CLICKHOUSE: &str = "clickhouse";

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CoordinatorConfig {
    #[serde(rename = "type")]
    pub(crate) r#type: String,
    pub(crate) address: String,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) tls: bool,
    pub(crate) max_queue_size: usize,
    #[serde(with = "xatu_common::duration")]
    pub(crate) batch_timeout: Duration,
    #[serde(with = "xatu_common::duration")]
    pub(crate) export_timeout: Duration,
    pub(crate) max_export_batch_size: usize,
    pub(crate) concurrent_execution_peers: i32,
    pub(crate) concurrent_consensus_peers: i32,
    pub(crate) clickhouse: CoordinatorClickHouseConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CoordinatorClickHouseConfig {
    pub(crate) dsn: String,
}

impl CoordinatorConfig {
    fn validate(&self) -> Result<()> {
        match self.r#type.as_str() {
            COORDINATOR_TYPE_XATU | "" => {
                if self.address.is_empty() {
                    bail!("address is required");
                }
            }
            COORDINATOR_TYPE_CLICKHOUSE => {
                if self.clickhouse.dsn.is_empty() {
                    bail!("clickhouse.dsn is required");
                }
            }
            other => bail!("unknown coordinator type {other:?}"),
        }
        Ok(())
    }
}

impl Default for CoordinatorConfig {
    fn default() -> Self {
        Self {
            r#type: COORDINATOR_TYPE_XATU.into(),
            address: String::new(),
            headers: HashMap::new(),
            tls: false,
            max_queue_size: 51200,
            batch_timeout: Duration::from_secs(5),
            export_timeout: Duration::from_secs(30),
            max_export_batch_size: 512,
            concurrent_execution_peers: 100,
            concurrent_consensus_peers: 100,
            clickhouse: CoordinatorClickHouseConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ExecutionConfig {
    pub(crate) retry_attempts: u32,
    #[serde(with = "xatu_common::duration")]
    pub(crate) retry_delay: Duration,
    #[serde(with = "xatu_common::duration")]
    pub(crate) dial_timeout: Duration,
    pub(crate) bootstrap_rpc_url: String,
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        Self {
            retry_attempts: 1,
            retry_delay: Duration::from_secs(60),
            dial_timeout: Duration::from_secs(15),
            bootstrap_rpc_url: String::new(),
        }
    }
}

impl ExecutionConfig {
    fn validate(&self) -> Result<()> {
        if self.retry_attempts == 0 {
            bail!("retryAttempts must be greater than 0");
        }
        if self.dial_timeout.is_zero() {
            bail!("dialTimeout must be greater than 0");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ConsensusConfig {
    pub(crate) retry_attempts: i64,
    #[serde(with = "xatu_common::duration")]
    pub(crate) retry_delay: Duration,
    #[serde(with = "xatu_common::duration")]
    pub(crate) dial_timeout: Duration,
    pub(crate) dial_concurrency: i64,
    #[serde(with = "xatu_common::duration")]
    pub(crate) cooloff_duration: Duration,
    #[serde(with = "xatu_common::duration")]
    pub(crate) connection_timeout: Duration,
}

impl Default for ConsensusConfig {
    fn default() -> Self {
        Self {
            retry_attempts: 1,
            retry_delay: Duration::from_secs(2),
            dial_timeout: Duration::from_secs(5),
            dial_concurrency: 10,
            cooloff_duration: Duration::from_secs(10),
            connection_timeout: Duration::from_secs(30),
        }
    }
}

impl ConsensusConfig {
    fn validate(&self) -> Result<()> {
        if self.dial_timeout.is_zero() {
            bail!("dialTimeout must be greater than 0");
        }
        if self.dial_concurrency <= 0 {
            bail!("dialConcurrency must be greater than 0");
        }
        if self.connection_timeout.is_zero() {
            bail!("connectionTimeout must be greater than 0");
        }
        if self.cooloff_duration.is_zero() {
            bail!("cooloffDuration must be greater than 0");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct StaticConfig {
    pub(crate) boot_nodes: Vec<String>,
    #[serde(rename = "discV4")]
    pub(crate) disc_v4: bool,
    #[serde(rename = "discV5")]
    pub(crate) disc_v5: bool,
    #[serde(with = "xatu_common::duration")]
    pub(crate) restart: Duration,
    pub(crate) execution: ExecutionConfig,
    pub(crate) consensus: ConsensusConfig,
    /// Keeps execution statuses from these networks only. When set, execution
    /// statuses are also sent to the outputs.
    pub(crate) network_ids: Vec<u64>,
    #[serde(deserialize_with = "hex_strings")]
    pub(crate) fork_id_hashes: Vec<String>,
    #[serde(deserialize_with = "hex_strings")]
    pub(crate) fork_digests: Vec<String>,
}

impl Default for StaticConfig {
    fn default() -> Self {
        Self {
            boot_nodes: Vec::new(),
            disc_v4: true,
            disc_v5: true,
            restart: Duration::from_secs(120),
            execution: ExecutionConfig::default(),
            consensus: ConsensusConfig::default(),
            network_ids: Vec::new(),
            fork_id_hashes: Vec::new(),
            fork_digests: Vec::new(),
        }
    }
}

impl StaticConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.boot_nodes.is_empty() {
            bail!("bootNodes is required");
        }
        if self.restart.is_zero() {
            bail!("restart must be greater than 0");
        }
        self.execution.validate().context("execution")?;
        self.consensus.validate().context("consensus")?;
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct XatuConfig {
    pub(crate) address: String,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) tls: bool,
    #[serde(rename = "discV4")]
    pub(crate) disc_v4: bool,
    #[serde(rename = "discV5")]
    pub(crate) disc_v5: bool,
    #[serde(with = "xatu_common::duration")]
    pub(crate) restart: Duration,
    pub(crate) network_ids: Vec<u64>,
    #[serde(deserialize_with = "hex_strings")]
    pub(crate) fork_id_hashes: Vec<String>,
    #[serde(deserialize_with = "hex_strings")]
    pub(crate) fork_digests: Vec<String>,
    pub(crate) execution: ExecutionConfig,
    pub(crate) consensus: ConsensusConfig,
    pub(crate) network_config: Option<DevnetConfig>,
    #[serde(skip)]
    pub(crate) boot_nodes: Vec<String>,
    #[serde(skip)]
    pub(crate) enodes: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct DevnetConfig {
    pub(crate) url: String,
}

impl Default for XatuConfig {
    fn default() -> Self {
        Self {
            address: String::new(),
            headers: HashMap::new(),
            tls: false,
            disc_v4: true,
            disc_v5: true,
            restart: Duration::from_secs(120),
            network_ids: Vec::new(),
            fork_id_hashes: Vec::new(),
            fork_digests: Vec::new(),
            execution: ExecutionConfig::default(),
            consensus: ConsensusConfig::default(),
            network_config: None,
            boot_nodes: Vec::new(),
            enodes: Vec::new(),
        }
    }
}

impl XatuConfig {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.restart.is_zero() {
            bail!("restart must be greater than 0");
        }
        self.execution.validate().context("execution")?;
        self.consensus.validate().context("consensus")?;
        if self.network_config.as_ref().is_some_and(|n| n.url.is_empty()) {
            bail!("url is required");
        }
        Ok(())
    }
}

// YAML 1.1 reads an unquoted `0xf0afd0e3` as an integer, which the Go decoder then stringifies.
fn hex_strings<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Item {
        S(String),
        N(u64),
    }
    let items: Option<Vec<Item>> = Option::deserialize(d)?;
    Ok(items
        .unwrap_or_default()
        .into_iter()
        .map(|i| match i {
            Item::S(s) => s,
            Item::N(n) => format!("0x{n:08x}"),
        })
        .collect())
}

pub(crate) enum P2pKind {
    Static(StaticConfig),
    Xatu(XatuConfig),
}

impl P2pKind {
    pub(crate) fn execution(&self) -> &ExecutionConfig {
        match self {
            Self::Static(c) => &c.execution,
            Self::Xatu(c) => &c.execution,
        }
    }

    pub(crate) fn consensus(&self) -> &ConsensusConfig {
        match self {
            Self::Static(c) => &c.consensus,
            Self::Xatu(c) => &c.consensus,
        }
    }

    pub(crate) fn network_ids(&self) -> &[u64] {
        match self {
            Self::Static(c) => &c.network_ids,
            Self::Xatu(c) => &c.network_ids,
        }
    }

    pub(crate) fn fork_id_hashes(&self) -> &[String] {
        match self {
            Self::Static(c) => &c.fork_id_hashes,
            Self::Xatu(c) => &c.fork_id_hashes,
        }
    }

    pub(crate) fn is_xatu(&self) -> bool {
        matches!(self, Self::Xatu(_))
    }
}

impl Config {
    pub(crate) fn validate(&self) -> Result<()> {
        self.p2p.validate().context("p2p config error")?;
        self.coordinator.validate().context("coordinator config error")?;
        for out in &self.outputs {
            if out.sink_type == "unknown" {
                bail!("output {}: sink type is required", out.name);
            }
        }
        self.tracing
            .validate()
            .map_err(|e| anyhow::anyhow!("tracing config error: {e}"))?;
        Ok(())
    }
}

impl P2pConfig {
    fn validate(&self) -> Result<()> {
        if self.p2p_type == "unknown" {
            bail!("p2p type is required");
        }
        let Some(eth) = &self.ethereum else {
            bail!("p2p ethereum config is required");
        };
        if eth.beacon_node_address.is_empty() {
            bail!("p2p ethereum config error: beaconNodeAddress is required");
        }
        Ok(())
    }

    fn raw(&self) -> serde_yaml::Value {
        match &self.config {
            Some(v) if !v.is_null() => v.clone(),
            _ => serde_yaml::Value::Mapping(serde_yaml::Mapping::default()),
        }
    }

    pub(crate) fn kind(&self) -> Result<P2pKind> {
        match self.p2p_type.as_str() {
            "static" => {
                let c: StaticConfig = serde_yaml::from_value(self.raw())?;
                c.validate()?;
                Ok(P2pKind::Static(c))
            }
            "xatu" => {
                let c: XatuConfig = serde_yaml::from_value(self.raw())?;
                c.validate()?;
                Ok(P2pKind::Xatu(c))
            }
            "unknown" => bail!("p2p type is required"),
            other => bail!("p2p type {other} is unknown"),
        }
    }

    pub(crate) fn parity(&self) -> Result<(Option<serde_json::Value>, Vec<String>)> {
        fn typed<T: serde::de::DeserializeOwned + Serialize>(
            raw: serde_yaml::Value,
            ignored: &mut Vec<String>,
        ) -> Result<serde_json::Value> {
            let c: T = serde_ignored::deserialize(raw, |p| ignored.push(format!("p2p.config.{p}")))?;
            Ok(serde_json::to_value(c)?)
        }
        let mut ignored = Vec::new();
        if self.config.as_ref().is_none_or(serde_yaml::Value::is_null) {
            return Ok((None, ignored));
        }
        let value = match self.p2p_type.as_str() {
            "static" => typed::<StaticConfig>(self.raw(), &mut ignored)?,
            "xatu" => typed::<XatuConfig>(self.raw(), &mut ignored)?,
            _ => serde_json::to_value(self.raw())?,
        };
        Ok((Some(value), ignored))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses_with_go_defaults() {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../example_discovery.yaml");
        let cfg: Config = xatu_common::config::load(std::path::Path::new(path)).unwrap();
        assert_eq!(cfg.coordinator.concurrent_consensus_peers, 100);
        assert_eq!(cfg.coordinator.batch_timeout, Duration::from_secs(5));
        let P2pKind::Static(s) = cfg.p2p.kind().unwrap() else {
            panic!("expected static p2p config");
        };
        assert!(s.disc_v4 && s.disc_v5);
        assert_eq!(s.restart, Duration::from_secs(120));
        assert_eq!(s.execution.dial_timeout, Duration::from_secs(15));
        assert_eq!(s.consensus.dial_concurrency, 10);
        assert!(s.boot_nodes[0].starts_with("enr:-Jq4QItoFUuug"));
        assert_eq!(
            format!("{:#}", cfg.validate().unwrap_err()),
            "p2p config error: p2p ethereum config is required"
        );
    }

    #[test]
    fn unquoted_hex_fork_ids_are_normalised() {
        let p2p: P2pConfig = serde_yaml::from_str(
            "type: xatu\nethereum: {beaconNodeAddress: x}\nconfig: {forkIdHashes: [0xf0afd0e3], forkDigests: ['0x09fb0a12']}",
        )
        .unwrap();
        let P2pKind::Xatu(x) = p2p.kind().unwrap() else {
            panic!("expected xatu p2p config");
        };
        assert_eq!(x.fork_id_hashes, vec!["0xf0afd0e3"]);
        assert_eq!(x.fork_digests, vec!["0x09fb0a12"]);
    }

    #[test]
    fn network_config_needs_a_url() {
        let p2p = |config: &str| -> P2pConfig {
            serde_yaml::from_str(&format!(
                "type: xatu\nethereum: {{beaconNodeAddress: x}}\nconfig: {config}"
            ))
            .unwrap()
        };
        let P2pKind::Xatu(x) = p2p("{networkConfig: {url: 'http://devnet'}}").kind().unwrap() else {
            panic!("expected xatu p2p config");
        };
        assert_eq!(x.network_config.unwrap().url, "http://devnet");
        let err = p2p("{networkConfig: {}}").kind().err().unwrap();
        assert_eq!(err.to_string(), "url is required");
    }
}
