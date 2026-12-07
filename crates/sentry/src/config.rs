use std::{collections::HashMap, path::Path, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use xatu_common::{observability::TracingConfig, output};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub preset: String,
    #[serde(rename = "logging")]
    pub logging_level: String,
    pub metrics_addr: String,
    pub pprof_addr: Option<String>,
    pub name: String,
    pub ethereum: EthereumConfig,
    pub execution: Option<ExecutionConfig>,
    pub outputs: Vec<output::Config>,
    pub labels: HashMap<String, String>,
    pub ntp_server: String,
    pub fork_choice: Option<ForkChoiceConfig>,
    pub beacon_committees: Option<EnabledConfig>,
    pub attestation_data: Option<AttestationDataConfig>,
    pub proposer_duty: Option<EnabledConfig>,
    pub validator_block: Option<ScheduleConfig>,
    pub beacon_blob: Option<EnabledConfig>,
    pub otlp: Option<crate::otlp::Config>,
    pub tracing: TracingConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            preset: String::new(),
            logging_level: "info".to_string(),
            metrics_addr: ":9090".to_string(),
            pprof_addr: None,
            name: String::new(),
            ethereum: EthereumConfig::default(),
            execution: Some(ExecutionConfig::default()),
            outputs: Vec::new(),
            labels: HashMap::new(),
            ntp_server: "time.google.com".to_string(),
            fork_choice: Some(ForkChoiceConfig::default()),
            beacon_committees: Some(EnabledConfig { enabled: false }),
            attestation_data: Some(AttestationDataConfig::default()),
            proposer_duty: Some(EnabledConfig { enabled: true }),
            validator_block: Some(ScheduleConfig::default()),
            beacon_blob: Some(EnabledConfig { enabled: false }),
            otlp: Some(crate::otlp::Config::default()),
            tracing: TracingConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EthereumConfig {
    pub beacon_node_address: String,
    pub override_network_name: String,
    pub beacon_node_headers: HashMap<String, String>,
    pub beacon_subscriptions: Option<Vec<String>>,
}

/// `execution`: the execution client the mempool and state size watchers use.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[expect(clippy::struct_excessive_bools, reason = "one switch per config key")]
#[serde(rename_all = "camelCase", default)]
pub struct ExecutionConfig {
    pub enabled: bool,
    pub eth_pending_txs_enabled: bool,
    pub tx_pool_content_enabled: bool,
    pub removed_txs_enabled: bool,
    pub websocket_enabled: bool,
    pub ws_address: String,
    pub rpc_address: String,
    pub headers: HashMap<String, String>,
    pub fetch_interval: i64,
    pub prune_duration: i64,
    pub processor_worker_count: i64,
    pub rpc_batch_size: i64,
    pub queue_size: i64,
    pub processing_interval: i64,
    pub max_concurrency: i64,
    pub circuit_breaker_failure_threshold: i64,
    pub circuit_breaker_reset_timeout: i64,
    pub state_size: Option<StateSizeConfig>,
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            eth_pending_txs_enabled: false,
            tx_pool_content_enabled: true,
            removed_txs_enabled: false,
            websocket_enabled: false,
            ws_address: String::new(),
            rpc_address: String::new(),
            headers: HashMap::new(),
            fetch_interval: 45,
            prune_duration: 384,
            processor_worker_count: 40,
            rpc_batch_size: 15,
            queue_size: 10000,
            processing_interval: 3000,
            max_concurrency: 3,
            circuit_breaker_failure_threshold: 5,
            circuit_breaker_reset_timeout: 30,
            state_size: Some(StateSizeConfig::default()),
        }
    }
}

impl ExecutionConfig {
    pub fn state_size_enabled(&self) -> bool {
        self.state_size.as_ref().is_some_and(|s| s.enabled)
    }

    fn validate(&self) -> Result<()> {
        if self.rpc_address.is_empty() {
            bail!("rpcAddress is required");
        }
        if self.websocket_enabled && self.ws_address.is_empty() {
            bail!("wsAddress is required when websocketEnabled is set");
        }
        let Some(state_size) = self.state_size.as_ref().filter(|s| s.enabled) else {
            return Ok(());
        };
        state_size.validate().map_err(|e| anyhow!("stateSize: {e}"))?;
        if state_size.trigger_mode == "block" && !self.websocket_enabled {
            bail!("stateSize: triggerMode \"block\" needs websocketEnabled");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StateSizeConfig {
    pub enabled: bool,
    pub trigger_mode: String,
    pub interval_seconds: i64,
}

impl Default for StateSizeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            trigger_mode: "head".to_string(),
            interval_seconds: 12,
        }
    }
}

impl StateSizeConfig {
    fn validate(&self) -> Result<()> {
        if !matches!(self.trigger_mode.as_str(), "head" | "block" | "interval") {
            bail!(
                "triggerMode must be \"head\", \"block\" or \"interval\", got {:?}",
                self.trigger_mode
            );
        }
        if self.trigger_mode == "interval" && self.interval_seconds <= 0 {
            bail!("intervalSeconds must be positive, got {}", self.interval_seconds);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct EnabledConfig {
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct IntervalConfig {
    pub enabled: bool,
    #[serde(with = "xatu_common::duration")]
    pub every: Duration,
}

impl Default for IntervalConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            every: Duration::from_secs(12),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AtConfig {
    pub enabled: bool,
    #[serde(deserialize_with = "durations", serialize_with = "serialize_durations")]
    pub slot_times: Vec<Duration>,
}

fn durations<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Duration>, D::Error> {
    let raw: Option<Vec<String>> = Option::deserialize(d)?;
    raw.unwrap_or_default()
        .iter()
        .map(|s| xatu_common::duration::parse(s).map_err(serde::de::Error::custom))
        .collect()
}

fn serialize_durations<S: Serializer>(v: &[Duration], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(v.iter().map(|d| format!("{}s", d.as_secs_f64())))
}

impl AtConfig {
    fn validate(&self) -> Result<()> {
        if self.enabled {
            if self.slot_times.is_empty() {
                bail!("at.slotTimes must be provided when at.enabled is true");
            }
            if self.slot_times.iter().any(|t| *t > Duration::from_secs(12)) {
                bail!("at.slotTimes must be less than 12s");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScheduleConfig {
    pub enabled: bool,
    pub interval: IntervalConfig,
    pub at: AtConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ForkChoiceConfig {
    pub enabled: bool,
    pub on_re_org_event: EnabledConfig,
    pub interval: IntervalConfig,
    pub at: AtConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AttestationDataConfig {
    pub enabled: bool,
    pub all_committees: bool,
    pub interval: IntervalConfig,
    pub at: AtConfig,
}

impl Config {
    pub fn fork_choice(&self) -> ForkChoiceConfig {
        self.fork_choice.clone().unwrap_or_default()
    }

    pub fn attestation_data(&self) -> AttestationDataConfig {
        self.attestation_data.clone().unwrap_or_default()
    }

    pub fn validator_block(&self) -> ScheduleConfig {
        self.validator_block.clone().unwrap_or_default()
    }

    pub fn execution_enabled(&self) -> bool {
        self.execution.as_ref().is_some_and(|e| e.enabled)
    }

    pub fn beacon_committees_enabled(&self) -> bool {
        self.beacon_committees.is_some_and(|c| c.enabled)
    }

    pub fn proposer_duty_enabled(&self) -> bool {
        self.proposer_duty
            .unwrap_or(EnabledConfig { enabled: true })
            .enabled
    }

    pub fn beacon_blob_enabled(&self) -> bool {
        self.beacon_blob.is_some_and(|c| c.enabled)
    }

    fn default_nil_sub_configs(&mut self) {
        self.execution.get_or_insert_with(ExecutionConfig::default);
        self.fork_choice.get_or_insert_with(ForkChoiceConfig::default);
        self.beacon_committees
            .get_or_insert(EnabledConfig { enabled: false });
        self.attestation_data
            .get_or_insert_with(AttestationDataConfig::default);
        self.proposer_duty.get_or_insert(EnabledConfig { enabled: true });
        self.validator_block.get_or_insert_with(ScheduleConfig::default);
        self.beacon_blob.get_or_insert(EnabledConfig { enabled: false });
        self.otlp.get_or_insert_with(crate::otlp::Config::default);
    }

    pub fn validate(&self) -> Result<()> {
        if self.ethereum.beacon_node_address.is_empty() {
            bail!("beaconNodeAddress is required");
        }
        for out in &self.outputs {
            if out.sink_type == "unknown" {
                bail!("output {}: sink type is required", out.name);
            }
            out.filter
                .validate()
                .map_err(|e| anyhow!("output {}: {e}", out.name))?;
        }
        self.fork_choice()
            .at
            .validate()
            .map_err(|e| anyhow!("invalid forkChoice config: {e}"))?;
        if let Some(execution) = self.execution.as_ref().filter(|e| e.enabled) {
            execution
                .validate()
                .map_err(|e| anyhow!("invalid execution config: {e}"))?;
        }
        if let Some(otlp) = &self.otlp {
            otlp.validate().map_err(|e| anyhow!("invalid otlp config: {e}"))?;
        }
        self.tracing
            .validate()
            .map_err(|e| anyhow!("invalid tracing config: {e}"))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct Overrides {
    pub metrics_addr: Option<String>,
    pub beacon_node_url: Option<String>,
    pub xatu_output_auth: Option<String>,
    pub preset: Option<String>,
}

#[derive(Debug)]
pub struct Preset {
    pub name: &'static str,
    pub aliases: &'static [&'static str],
    pub value: &'static str,
}

pub const PRESETS: &[Preset] = &[
    Preset {
        name: "ethpandaops",
        aliases: &["ethpandaops-production"],
        value: include_str!("presets/ethpandaops.yaml"),
    },
    Preset {
        name: "ethpandaops-staging",
        aliases: &["ethpandaops-staging"],
        value: include_str!("presets/ethpandaops-staging.yaml"),
    },
    Preset {
        name: "docker-compose",
        aliases: &[],
        value: include_str!("presets/docker-compose.yaml"),
    },
];

pub fn get_preset(name: &str) -> Result<&'static Preset> {
    PRESETS
        .iter()
        .find(|p| p.name == name || p.aliases.contains(&name))
        .ok_or_else(|| anyhow!("preset {name} not found"))
}

// Mappings merge key by key; every other value is replaced.
fn merge(base: &mut serde_yaml::Value, overlay: serde_yaml::Value) {
    match (base, overlay) {
        (serde_yaml::Value::Mapping(b), serde_yaml::Value::Mapping(o)) => {
            for (k, v) in o {
                match b.get_mut(&k) {
                    Some(existing) if existing.is_mapping() && v.is_mapping() => merge(existing, v),
                    _ => {
                        b.insert(k, v);
                    }
                }
            }
        }
        (b, o) => *b = o,
    }
}

/// The config file as read, before presets and overrides.
pub struct File {
    doc: serde_yaml::Value,
    pub config: Config,
}

impl File {
    /// A config block that is already expanded, such as a `xatu run`
    /// service's `config`.
    pub fn from_value(mut doc: serde_yaml::Value) -> Result<Self> {
        if doc.is_null() {
            doc = serde_yaml::Value::Mapping(serde_yaml::Mapping::default());
        }
        xatu_common::config::strip_nulls(&mut doc);
        let config = serde_yaml::from_value(doc.clone()).context("parsing config")?;
        Ok(Self { doc, config })
    }
}

/// Reads the config file: a missing
/// file is only allowed when a preset was given on the command line.
pub fn read(path: &Path, allow_missing: bool) -> Result<File> {
    let doc = match std::fs::read_to_string(path) {
        Ok(raw) => {
            let expanded = xatu_common::config::expand_env(&raw)?;
            xatu_common::config::parse_yaml(&expanded)
                .with_context(|| format!("parsing config {}", path.display()))?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && allow_missing => {
            serde_yaml::Value::Mapping(serde_yaml::Mapping::default())
        }
        Err(e) => return Err(xatu_common::config::open_error(path, &e)),
    };
    let config = serde_yaml::from_value(doc.clone()).context("parsing config")?;
    Ok(File { doc, config })
}

impl File {
    /// The `--preset` flag replaces the file's `preset` key.
    pub fn set_preset(&mut self, name: &str) {
        if let serde_yaml::Value::Mapping(m) = &mut self.doc {
            m.insert("preset".into(), name.into());
        }
        name.clone_into(&mut self.config.preset);
    }

    /// Applies the preset and the overrides and validates the result.
    pub fn resolve(mut self, overrides: &Overrides) -> Result<(Config, Option<&'static Preset>)> {
        let preset_name = overrides
            .preset
            .clone()
            .or_else(|| (!self.config.preset.is_empty()).then(|| self.config.preset.clone()));

        let mut preset = None;
        if let Some(name) = preset_name {
            let p = get_preset(&name).map_err(|e| anyhow!("failed to get preset: {e}"))?;
            tracing::info!(module = "sentry", preset = %name, "Applying preset");
            let overlay: serde_yaml::Value = serde_yaml::from_str(p.value)
                .map_err(|e| anyhow!("failed to merge config and preset: {e}"))?;
            merge(&mut self.doc, overlay);
            self.config = serde_yaml::from_value(self.doc)
                .map_err(|e| anyhow!("failed to merge config and preset: {e}"))?;
            preset = Some(p);
        }
        let mut config = self.config;

        if let Some(url) = &overrides.beacon_node_url {
            tracing::info!(module = "sentry", "Overriding beacon node URL");
            config.ethereum.beacon_node_address.clone_from(url);
        }
        if let Some(addr) = &overrides.metrics_addr {
            tracing::info!(module = "sentry", address = %addr, "Overriding metrics address");
            config.metrics_addr.clone_from(addr);
        }
        if let Some(auth) = &overrides.xatu_output_auth {
            for out in config.outputs.iter_mut().filter(|o| o.sink_type == "xatu") {
                set_authorization(out, auth);
            }
        }

        config.default_nil_sub_configs();
        config.validate()?;
        Ok((config, preset))
    }
}

fn set_authorization(out: &mut output::Config, value: &str) {
    let mut cfg = match out.config.take() {
        Some(serde_yaml::Value::Mapping(m)) => m,
        _ => serde_yaml::Mapping::default(),
    };
    let mut headers = match cfg.remove("headers") {
        Some(serde_yaml::Value::Mapping(m)) => m,
        _ => serde_yaml::Mapping::default(),
    };
    headers.retain(|k, _| {
        !k.as_str()
            .is_some_and(|k| k.eq_ignore_ascii_case("authorization"))
    });
    headers.insert("authorization".into(), value.into());
    cfg.insert("headers".into(), serde_yaml::Value::Mapping(headers));
    out.config = Some(serde_yaml::Value::Mapping(cfg));
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempPath(std::path::PathBuf);

    impl TempPath {
        fn new(content: &str) -> Self {
            let p = std::env::temp_dir().join(format!("sentry-cfg-{}.yaml", uuid::Uuid::new_v4()));
            std::fs::write(&p, content).unwrap();
            Self(p)
        }
    }

    impl Drop for TempPath {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn load(content: &str, overrides: &Overrides) -> Result<(Config, Option<&'static Preset>)> {
        let f = TempPath::new(content);
        read(&f.0, false)?.resolve(overrides)
    }

    #[test]
    fn example_config_parses_with_defaults() {
        let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../example_sentry.yaml"))
            .unwrap();
        let (cfg, preset) = load(&raw, &Overrides::default()).unwrap();
        assert!(preset.is_none());
        assert_eq!(cfg.name, "example-instance");
        assert_eq!(cfg.ethereum.beacon_node_address, "http://localhost:5052");
        assert!(cfg.beacon_committees_enabled());
        assert!(cfg.proposer_duty_enabled());
        assert_eq!(cfg.fork_choice().interval.every, Duration::from_secs(30));
        assert_eq!(cfg.outputs.len(), 3);
        let execution = cfg.execution.unwrap();
        assert_eq!(execution.rpc_address, "http://localhost:8545");
        assert_eq!(execution.fetch_interval, 45);
        assert!(execution.tx_pool_content_enabled);
    }

    #[test]
    fn preset_and_overrides_apply() {
        let o = Overrides {
            beacon_node_url: Some("http://b".into()),
            xatu_output_auth: Some("Basic x".into()),
            preset: Some("ethpandaops".into()),
            ..Default::default()
        };
        let (cfg, preset) = load(
            "ethereum:\n  beaconNodeAddress: http://a\nproposerDuty:\n  enabled: true\nlabels:\n  a: b\n",
            &o,
        )
        .unwrap();
        assert_eq!(preset.map(|p| p.name), Some("ethpandaops"));
        assert_eq!(cfg.preset, "ethpandaops-production");
        assert_eq!(cfg.ethereum.beacon_node_address, "http://b");
        assert!(!cfg.proposer_duty_enabled());
        assert_eq!(cfg.labels.get("a").map(String::as_str), Some("b"));
        let headers = cfg.outputs[0].config.as_ref().unwrap().get("headers").unwrap();
        assert_eq!(headers.get("authorization").unwrap().as_str(), Some("Basic x"));
        assert!(headers.get("Authorization").is_none());
    }

    #[test]
    fn preset_flag_allows_a_missing_file() {
        let path = std::env::temp_dir().join(format!("sentry-missing-{}.yaml", uuid::Uuid::new_v4()));
        let err = read(&path, false).err().unwrap();
        assert!(err.to_string().starts_with("open "));
        let mut file = read(&path, true).unwrap();
        file.set_preset("docker-compose");
        let err = file.resolve(&Overrides::default()).unwrap_err();
        assert_eq!(err.to_string(), "beaconNodeAddress is required");
    }

    #[test]
    fn missing_beacon_address_fails() {
        let err = load("name: x\n", &Overrides::default()).unwrap_err();
        assert!(err.to_string().contains("beaconNodeAddress is required"));
    }

    #[test]
    fn tracing_is_validated() {
        let err = load(
            "ethereum:\n  beaconNodeAddress: http://a\ntracing:\n  sampling:\n    rate: 2\n",
            &Overrides::default(),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .starts_with("invalid tracing config: sampling.rate")
        );
    }

    #[test]
    fn otlp_defaults_and_validation() {
        let base = "ethereum:\n  beaconNodeAddress: http://a\n";
        for doc in [
            base.to_string(),
            format!("{base}otlp:\n"),
            format!("{base}otlp: {{}}\n"),
        ] {
            let (cfg, _) = load(&doc, &Overrides::default()).unwrap();
            let otlp = cfg.otlp.unwrap();
            assert!(!otlp.enabled);
            assert_eq!(
                (otlp.grpc_addr.as_str(), otlp.http_addr.as_str()),
                (":4317", ":4318")
            );
            assert_eq!(otlp.metric_name_prefixes, Vec::<String>::new());
            assert!(!otlp.omit_event_ids);
        }
        let (cfg, _) = load(
            &format!(
                "{base}otlp:\n  enabled: true\n  httpAddr: \"\"\n  omitEventIds: true\n  metricNamePrefixes:\n    - eth.cl.gossip.\n"
            ),
            &Overrides::default(),
        )
        .unwrap();
        let otlp = cfg.otlp.unwrap();
        assert!(otlp.enabled);
        assert_eq!((otlp.grpc_addr.as_str(), otlp.http_addr.as_str()), (":4317", ""));
        assert_eq!(otlp.metric_name_prefixes, ["eth.cl.gossip."]);
        assert!(otlp.omit_event_ids);
        let err = load(
            &format!("{base}otlp:\n  enabled: true\n  grpcAddr: \"\"\n  httpAddr: \"\"\n"),
            &Overrides::default(),
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid otlp config: otlp: grpcAddr or httpAddr is required when enabled"
        );
    }

    #[test]
    fn execution_is_validated_only_when_enabled() {
        let base = "ethereum:\n  beaconNodeAddress: http://a\n";
        assert!(
            load(
                &format!("{base}execution:\n  enabled: false\n"),
                &Overrides::default()
            )
            .is_ok()
        );
        let err = load(
            &format!("{base}execution:\n  enabled: true\n"),
            &Overrides::default(),
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid execution config: rpcAddress is required"
        );
        let err = load(
            &format!(
                "{base}execution:\n  enabled: true\n  rpcAddress: http://x\n  stateSize:\n    enabled: true\n    triggerMode: block\n"
            ),
            &Overrides::default(),
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid execution config: stateSize: triggerMode \"block\" needs websocketEnabled"
        );
    }
}
