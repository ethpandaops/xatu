use std::{collections::HashMap, time::Duration};

use anyhow::{Result, bail};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use xatu_common::output;

fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

fn serialize_durations<S: Serializer>(v: &[Duration], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(v.iter().map(|d| format!("{}s", d.as_secs_f64())))
}

fn durations<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Duration>, D::Error> {
    let raw: Option<Vec<String>> = Option::deserialize(d)?;
    raw.unwrap_or_default()
        .iter()
        .map(|s| xatu_common::duration::parse(s).map_err(serde::de::Error::custom))
        .collect()
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Config {
    #[serde(rename = "logging", deserialize_with = "null_default")]
    pub(crate) logging_level: String,
    #[serde(deserialize_with = "null_default")]
    pub(crate) metrics_addr: String,
    pub(crate) pprof_addr: Option<String>,
    pub(crate) probe_addr: Option<String>,
    #[serde(deserialize_with = "null_default")]
    pub(crate) name: String,
    #[serde(deserialize_with = "null_default")]
    pub(crate) ethereum: EthereumConfig,
    #[serde(deserialize_with = "null_default")]
    pub(crate) outputs: Vec<output::Config>,
    #[serde(deserialize_with = "null_default")]
    pub(crate) labels: HashMap<String, String>,
    #[serde(deserialize_with = "null_default")]
    pub(crate) ntp_server: String,
    #[serde(deserialize_with = "null_default")]
    pub(crate) schedule: Schedule,
    #[serde(deserialize_with = "null_default")]
    pub(crate) relays: Vec<RelayConfig>,
    pub(crate) fetch_proposer_payload_delivered: Option<bool>,
    #[serde(deserialize_with = "null_default")]
    pub(crate) validator_registrations: RegistrationsConfig,
    pub(crate) coordinator: Option<CoordinatorConfig>,
    pub(crate) consistency: Option<ConsistencyConfig>,
    #[serde(deserialize_with = "null_default")]
    pub(crate) tracing: xatu_common::observability::TracingConfig,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct EthereumConfig {
    #[serde(deserialize_with = "null_default")]
    pub(crate) network: String,
    #[serde(deserialize_with = "null_default")]
    pub(crate) beacon_node_url: String,
    #[serde(deserialize_with = "null_default")]
    pub(crate) beacon_node_headers: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Schedule {
    #[serde(deserialize_with = "durations", serialize_with = "serialize_durations")]
    pub(crate) at_slot_times: Vec<Duration>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct RelayConfig {
    #[serde(deserialize_with = "null_default")]
    pub(crate) url: String,
    #[serde(deserialize_with = "null_default")]
    pub(crate) name: String,
    pub(crate) batch: Option<BatchConfig>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct BatchConfig {
    pub(crate) max_limit: i64,
    pub(crate) disable_bid_trace_cursor: bool,
    pub(crate) disable_payload_cursor: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct RegistrationsConfig {
    pub(crate) enabled: Option<bool>,
    pub(crate) num_shards: i64,
    pub(crate) shard: i64,
    #[serde(with = "xatu_common::duration")]
    pub(crate) active_validators_fetch_interval: Duration,
    #[serde(with = "xatu_common::duration")]
    pub(crate) target_sweep_duration: Duration,
    pub(crate) workers: i64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct CoordinatorConfig {
    #[serde(deserialize_with = "null_default")]
    pub(crate) address: String,
    #[serde(deserialize_with = "null_default")]
    pub(crate) headers: HashMap<String, String>,
    pub(crate) tls: bool,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ConsistencyConfig {
    #[serde(with = "xatu_common::duration")]
    pub(crate) check_every_duration: Duration,
    pub(crate) rate_limit_per_relay: f64,
    pub(crate) batch_size: i64,
    pub(crate) backfill: Option<BackfillConfig>,
    pub(crate) forward_fill: Option<ForwardFillConfig>,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct BackfillConfig {
    pub(crate) enabled: bool,
    pub(crate) to_slot: u64,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct ForwardFillConfig {
    pub(crate) enabled: bool,
    pub(crate) trail_distance: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Override {
    pub(crate) metrics_addr: Option<String>,
}

impl Config {
    pub(crate) fn load(path: &std::path::Path) -> Result<Self> {
        let mut config: Config = xatu_common::config::load(path)?;
        config.apply_defaults();
        Ok(config)
    }

    pub(crate) fn apply_defaults(&mut self) {
        if self.logging_level.is_empty() {
            self.logging_level = "info".into();
        }
        if self.metrics_addr.is_empty() {
            self.metrics_addr = ":9090".into();
        }
        if self.ntp_server.is_empty() {
            self.ntp_server = "time.google.com".into();
        }
        if self.fetch_proposer_payload_delivered.is_none() {
            self.fetch_proposer_payload_delivered = Some(true);
        }
        let r = &mut self.validator_registrations;
        if r.enabled.is_none() {
            r.enabled = Some(false);
        }
        if r.num_shards == 0 {
            r.num_shards = 1;
        }
        if r.active_validators_fetch_interval.is_zero() {
            r.active_validators_fetch_interval = Duration::from_hours(24);
        }
        if r.target_sweep_duration.is_zero() {
            r.target_sweep_duration = Duration::from_hours(336);
        }
        if r.workers == 0 {
            r.workers = 10;
        }
        if let Some(c) = &mut self.consistency {
            if c.check_every_duration.is_zero() {
                c.check_every_duration = Duration::from_secs(1);
            }
            if c.rate_limit_per_relay == 0.0 {
                c.rate_limit_per_relay = 0.5;
            }
            if c.batch_size == 0 {
                c.batch_size = 200;
            }
            if let Some(f) = &mut c.forward_fill
                && f.trail_distance == 0
            {
                f.trail_distance = 4;
            }
        }
    }

    pub(crate) fn fetch_proposer_payload_delivered(&self) -> bool {
        self.fetch_proposer_payload_delivered.unwrap_or(true)
    }

    pub(crate) fn registrations_enabled(&self) -> bool {
        self.validator_registrations.enabled.unwrap_or(false)
    }

    pub(crate) fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            bail!("name is required");
        }
        if self.ethereum.network.is_empty() {
            bail!("invalid ethereum config: network is required");
        }
        if self.ethereum.beacon_node_url.is_empty() {
            bail!("invalid ethereum config: beaconNodeUrl is required");
        }
        if self.schedule.at_slot_times.is_empty() {
            bail!("invalid schedule config: atSlotTimes must be provided");
        }
        for o in &self.outputs {
            if o.sink_type == "unknown" {
                bail!("invalid output config {}: sink type is required", o.name);
            }
        }
        for relay in &self.relays {
            if relay.url.is_empty() {
                bail!("invalid relay config {}: url is required", relay.name);
            }
            if relay.name.is_empty() {
                bail!("invalid relay config {}: name is required", relay.name);
            }
        }
        let r = &self.validator_registrations;
        if r.num_shards < 1 {
            bail!("invalid validator registrations config: numShards must be greater than 0");
        }
        if r.shard < 0 || r.shard >= r.num_shards {
            bail!("invalid validator registrations config: shard must be between 0 and numShards");
        }
        if let Some(c) = &self.consistency {
            c.validate()
                .map_err(|e| anyhow::anyhow!("invalid consistency config: {e}"))?;
        }
        self.tracing
            .validate()
            .map_err(|e| anyhow::anyhow!("invalid tracing config: {e}"))?;
        Ok(())
    }

    pub(crate) fn apply_overrides(&mut self, o: &Override) {
        if let Some(addr) = &o.metrics_addr {
            tracing::info!(address = %addr, "Overriding metrics address");
            self.metrics_addr.clone_from(addr);
        }
    }
}

impl ConsistencyConfig {
    fn validate(&self) -> Result<()> {
        if self.check_every_duration.is_zero() {
            bail!("checkEveryDuration must be positive");
        }
        if self.rate_limit_per_relay.is_nan() || self.rate_limit_per_relay <= 0.0 {
            bail!("rateLimitPerRelay must be positive (supports decimals, e.g., 0.5 for 1 req/2s)");
        }
        self.request_interval()?;
        if self.batch_size <= 0 {
            bail!("batchSize must be positive");
        }
        if self.batch_size > 200 {
            bail!("batchSize exceeds maximum allowed value of 200 (relay API limit)");
        }
        if let Some(f) = &self.forward_fill
            && f.enabled
        {
            if f.trail_distance == 0 {
                bail!("forwardFill.trailDistance must be greater than 0 when forward fill is enabled");
            }
            if f.trail_distance > 1000 {
                bail!("forwardFill.trailDistance exceeds maximum allowed value of 1000 slots (~3.3 hours)");
            }
        }
        Ok(())
    }

    pub(crate) fn request_interval(&self) -> Result<Duration> {
        Duration::try_from_secs_f64(1.0 / self.rate_limit_per_relay)
            .map_err(|_| anyhow::anyhow!("rateLimitPerRelay {} is too small", self.rate_limit_per_relay))
    }

    pub(crate) fn backfill_enabled(&self) -> bool {
        self.backfill.as_ref().is_some_and(|b| b.enabled)
    }

    pub(crate) fn forward_fill_enabled(&self) -> bool {
        self.forward_fill.as_ref().is_some_and(|f| f.enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Config {
        let mut c: Config = serde_yaml::from_str(yaml).unwrap();
        c.apply_defaults();
        c
    }

    #[test]
    fn example_config_parses_with_defaults() {
        let raw = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../example_relay_monitor.yaml"
        ))
        .unwrap();
        let c = parse(&raw);
        assert_eq!(c.name, "example-instance");
        assert_eq!(c.metrics_addr, ":9097");
        assert_eq!(c.relays.len(), 10);
        assert_eq!(
            c.schedule.at_slot_times,
            vec![Duration::from_secs(4), Duration::from_secs(12)]
        );
        let consistency = c.consistency.as_ref().unwrap();
        assert_eq!(consistency.check_every_duration, Duration::from_secs(5));
        assert_eq!(consistency.batch_size, 200);
        assert!((consistency.rate_limit_per_relay - 0.5).abs() < f64::EPSILON);
        assert_eq!(consistency.forward_fill.as_ref().unwrap().trail_distance, 4);
        assert_eq!(c.coordinator.as_ref().unwrap().address, "localhost:8080");
        assert!(c.coordinator.as_ref().unwrap().headers.is_empty());
        assert_eq!(c.validator_registrations.num_shards, 1);
        assert_eq!(c.validator_registrations.workers, 10);
        assert!(!c.registrations_enabled());
        assert_eq!(
            c.validate().unwrap_err().to_string(),
            "invalid ethereum config: beaconNodeUrl is required"
        );
    }

    #[test]
    fn validation_errors() {
        let base = "name: a\nethereum: {network: mainnet, beaconNodeUrl: http://x}\n";
        assert_eq!(
            parse(base).validate().unwrap_err().to_string(),
            "invalid schedule config: atSlotTimes must be provided"
        );
        let with_schedule = format!("{base}schedule: {{atSlotTimes: [4s]}}\n");
        assert!(parse(&with_schedule).validate().is_ok());
        let bad_batch = format!("{with_schedule}consistency: {{batchSize: 300}}\n");
        assert_eq!(
            parse(&bad_batch).validate().unwrap_err().to_string(),
            "invalid consistency config: batchSize exceeds maximum allowed value of 200 (relay API limit)"
        );
        for rate in [".nan", "1.0e-300"] {
            let bad_rate = format!("{with_schedule}consistency: {{rateLimitPerRelay: {rate}}}\n");
            assert!(parse(&bad_rate).validate().is_err(), "{rate}");
        }
        let bad_shard = format!("{with_schedule}validatorRegistrations: {{numShards: 2, shard: 2}}\n");
        assert_eq!(
            parse(&bad_shard).validate().unwrap_err().to_string(),
            "invalid validator registrations config: shard must be between 0 and numShards"
        );
    }

    #[test]
    fn payload_delivered_fetching_defaults_on_and_can_be_disabled() {
        assert!(parse("{}\n").fetch_proposer_payload_delivered());
        assert!(!parse("fetchProposerPayloadDelivered: false\n").fetch_proposer_payload_delivered());
    }
}
