use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use xatu_clickhouse::config::{ClickHouseConfig, TlsConfig};
use xatu_common::duration::{self, Signed};
use xatu_proto::xatu::event::Name;

fn d(s: &str) -> Duration {
    duration::parse(s).unwrap_or_default()
}

fn sd(s: &str) -> Signed {
    d(s).into()
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_logging")]
    pub logging: String,
    #[serde(default = "default_metrics_addr")]
    pub metrics_addr: String,
    #[serde(default)]
    pub pprof_addr: Option<String>,
    #[serde(default)]
    pub kafka: KafkaConfig,
    #[serde(default)]
    pub clickhouse: ClickHouseConfig,
    #[serde(default)]
    pub disabled_events: Vec<String>,
    #[serde(default)]
    pub tracing: xatu_common::observability::StrictTracingConfig,
}

fn default_logging() -> String {
    "info".into()
}

fn default_metrics_addr() -> String {
    ":9090".into()
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.metrics_addr.is_empty() {
            bail!("metricsAddr is required");
        }
        self.kafka.validate()?;
        self.clickhouse.validate()?;
        if self.clickhouse.chgo.group_retry_base_delay.get().is_zero() {
            bail!("clickhouse.chgo: groupRetryBaseDelay must be > 0");
        }
        if self.clickhouse.chgo.group_retry_max_delay.get().is_zero() {
            bail!("clickhouse.chgo: groupRetryMaxDelay must be > 0");
        }
        self.disabled_event_enums()?;
        self.tracing
            .validate()
            .map_err(|e| anyhow::anyhow!("invalid tracing config: {e}"))?;
        Ok(())
    }

    pub fn disabled_event_enums(&self) -> Result<Vec<Name>> {
        let mut out = Vec::new();
        let mut invalid = Vec::new();
        for name in &self.disabled_events {
            match Name::from_str_name(name) {
                Some(n) => out.push(n),
                None => invalid.push(name.clone()),
            }
        }
        if !invalid.is_empty() {
            invalid.sort();
            bail!("unknown disabledEvents: {}", invalid.join(", "));
        }
        Ok(out)
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TopicOverride {
    pub output_batch_count: Option<i64>,
    #[serde(default)]
    pub output_batch_period: Option<Signed>,
    pub max_in_flight: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SaslConfig {
    #[serde(default = "default_mechanism")]
    pub mechanism: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub password_file: String,
}

fn default_mechanism() -> String {
    "PLAIN".into()
}

impl SaslConfig {
    pub fn validate(&self) -> Result<()> {
        let mechanism = self.mechanism.trim().to_uppercase();
        if !mechanism.is_empty()
            && !["PLAIN", "SCRAM-SHA-256", "SCRAM-SHA-512", "OAUTHBEARER"].contains(&mechanism.as_str())
        {
            bail!(
                "kafka.sasl: unsupported mechanism {:?} (supported: PLAIN, SCRAM-SHA-256, SCRAM-SHA-512, OAUTHBEARER)",
                self.mechanism
            );
        }
        if self.password.is_empty() && self.password_file.is_empty() {
            bail!("kafka.sasl: password or passwordFile is required");
        }
        if !self.password.is_empty() && !self.password_file.is_empty() {
            bail!("kafka.sasl: only one of password or passwordFile can be set");
        }
        if mechanism == "OAUTHBEARER" {
            return Ok(());
        }
        if self.user.is_empty() {
            bail!("kafka.sasl: user is required");
        }
        Ok(())
    }

    pub fn secret(&self) -> Result<String> {
        if !self.password.is_empty() {
            return Ok(self.password.clone());
        }
        if self.password_file.is_empty() {
            return Ok(String::new());
        }
        let data = std::fs::read_to_string(&self.password_file)
            .map_err(|e| anyhow::anyhow!("reading sasl password file: {e}"))?;
        Ok(data.trim().to_string())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KafkaConfig {
    #[serde(default)]
    pub brokers: Vec<String>,
    #[serde(default)]
    pub topics: Vec<String>,
    #[serde(default)]
    pub consumer_group: String,
    #[serde(default, rename = "clientId")]
    pub client_id: String,
    #[serde(default = "default_encoding")]
    pub encoding: String,
    #[serde(default)]
    pub tls: TlsConfig,
    #[serde(default, rename = "sasl")]
    pub sasl_config: Option<SaslConfig>,
    #[serde(default = "default_one")]
    pub fetch_min_bytes: i64,
    #[serde(default = "default_fetch_wait")]
    pub fetch_wait_max_ms: i64,
    #[serde(default = "default_partition_fetch")]
    pub max_partition_fetch_bytes: i64,
    #[serde(default = "default_fetch_max")]
    pub fetch_max_bytes: i64,
    #[serde(default = "default_session_timeout")]
    pub session_timeout_ms: i64,
    #[serde(default = "default_rebalance_timeout")]
    pub rebalance_timeout: Signed,
    #[serde(default = "default_offset")]
    pub offset_default: String,
    #[serde(default = "default_new_topic_max_age")]
    pub new_topic_max_age: Signed,
    #[serde(default = "default_commit_interval")]
    pub commit_interval: Signed,
    #[serde(default = "default_shutdown_timeout")]
    pub shutdown_timeout: Signed,
    #[serde(default)]
    pub rejected_topic: String,
    #[serde(default = "default_topic_refresh")]
    pub topic_refresh_interval: Signed,
    #[serde(default = "default_lag_poll")]
    pub lag_poll_interval: Signed,
    #[serde(default = "default_connect_timeout")]
    pub connect_timeout: Signed,
    #[serde(default = "default_batch_count")]
    pub output_batch_count: i64,
    #[serde(default = "default_batch_period")]
    pub output_batch_period: Signed,
    #[serde(default = "default_max_in_flight")]
    pub max_in_flight: i64,
    #[serde(default)]
    pub topic_overrides: BTreeMap<String, TopicOverride>,
}

fn default_encoding() -> String {
    "json".into()
}
fn default_one() -> i64 {
    1
}
fn default_fetch_wait() -> i64 {
    250
}
fn default_partition_fetch() -> i64 {
    3_145_728
}
fn default_fetch_max() -> i64 {
    10_485_760
}
fn default_session_timeout() -> i64 {
    30_000
}
fn default_rebalance_timeout() -> Signed {
    sd("15s")
}
fn default_offset() -> String {
    "earliest".into()
}
fn default_new_topic_max_age() -> Signed {
    sd("24h")
}
fn default_commit_interval() -> Signed {
    sd("5s")
}
fn default_shutdown_timeout() -> Signed {
    sd("30s")
}
fn default_topic_refresh() -> Signed {
    sd("60s")
}
fn default_lag_poll() -> Signed {
    sd("30s")
}
fn default_connect_timeout() -> Signed {
    sd("10s")
}
fn default_batch_count() -> i64 {
    10_000
}
fn default_batch_period() -> Signed {
    sd("5s")
}
fn default_max_in_flight() -> i64 {
    64
}

impl Default for KafkaConfig {
    fn default() -> Self {
        Self {
            brokers: Vec::new(),
            topics: Vec::new(),
            consumer_group: String::new(),
            client_id: String::new(),
            encoding: default_encoding(),
            tls: TlsConfig::default(),
            sasl_config: None,
            fetch_min_bytes: 1,
            fetch_wait_max_ms: 250,
            max_partition_fetch_bytes: default_partition_fetch(),
            fetch_max_bytes: default_fetch_max(),
            session_timeout_ms: default_session_timeout(),
            rebalance_timeout: default_rebalance_timeout(),
            offset_default: default_offset(),
            new_topic_max_age: default_new_topic_max_age(),
            commit_interval: default_commit_interval(),
            shutdown_timeout: default_shutdown_timeout(),
            rejected_topic: String::new(),
            topic_refresh_interval: default_topic_refresh(),
            lag_poll_interval: default_lag_poll(),
            connect_timeout: default_connect_timeout(),
            output_batch_count: default_batch_count(),
            output_batch_period: default_batch_period(),
            max_in_flight: default_max_in_flight(),
            topic_overrides: BTreeMap::new(),
        }
    }
}

impl KafkaConfig {
    pub fn validate(&self) -> Result<()> {
        if self.brokers.is_empty() {
            bail!("kafka: at least one broker is required");
        }
        if self.topics.is_empty() {
            bail!("kafka: at least one topic pattern is required");
        }
        if self.consumer_group.is_empty() {
            bail!("kafka: consumerGroup is required");
        }
        if self.encoding != "json" && self.encoding != "protobuf" {
            bail!("kafka: encoding must be 'json' or 'protobuf'");
        }
        if self.offset_default != "earliest" && self.offset_default != "latest" {
            bail!("kafka: offsetDefault must be 'earliest' or 'latest'");
        }
        if self.new_topic_max_age.is_negative() {
            bail!("kafka: newTopicMaxAge must be >= 0");
        }
        if self.session_timeout_ms <= 0 {
            bail!("kafka: sessionTimeoutMs must be > 0");
        }
        if self.rebalance_timeout.get() < Duration::from_millis(100) {
            bail!("kafka: rebalanceTimeout must be >= 100ms");
        }
        if self.commit_interval.get().is_zero() {
            bail!("kafka: commitInterval must be positive");
        }
        if self.shutdown_timeout.get().is_zero() {
            bail!("kafka: shutdownTimeout must be > 0");
        }
        if self.topic_refresh_interval.is_negative() {
            bail!("kafka: topicRefreshInterval must be >= 0");
        }
        if self.output_batch_count < 0 {
            bail!("kafka: outputBatchCount must be >= 0");
        }
        if self.output_batch_period.is_negative() {
            bail!("kafka: outputBatchPeriod must be >= 0");
        }
        if self.max_in_flight < 1 {
            bail!("kafka: maxInFlight must be >= 1");
        }
        if self.fetch_min_bytes < 1 {
            bail!("kafka: fetchMinBytes must be >= 1");
        }
        if self.fetch_wait_max_ms <= 0 {
            bail!("kafka: fetchWaitMaxMs must be > 0");
        }
        if self.max_partition_fetch_bytes < 1 {
            bail!("kafka: maxPartitionFetchBytes must be >= 1");
        }
        if self.fetch_max_bytes < 1 {
            bail!("kafka: fetchMaxBytes must be >= 1");
        }
        if self.lag_poll_interval.is_negative() {
            bail!("kafka: lagPollInterval must be >= 0");
        }
        if self.connect_timeout.is_negative() {
            bail!("kafka: connectTimeout must be >= 0");
        }
        for (topic, o) in &self.topic_overrides {
            if o.output_batch_count.is_some_and(|c| c < 0) {
                bail!("kafka.topicOverrides.{topic}: outputBatchCount must be >= 0");
            }
            if o.output_batch_period.is_some_and(Signed::is_negative) {
                bail!("kafka.topicOverrides.{topic}: outputBatchPeriod must be >= 0");
            }
            if o.max_in_flight.is_some_and(|c| c < 1) {
                bail!("kafka.topicOverrides.{topic}: maxInFlight must be >= 1");
            }
        }
        self.tls.validate().map_err(|e| anyhow::anyhow!("kafka.{e}"))?;
        if let Some(sasl) = &self.sasl_config {
            sasl.validate()?;
        }
        Ok(())
    }

    #[must_use]
    pub fn apply_topic_override(&self, topic: &str) -> Self {
        let mut out = self.clone();
        if let Some(o) = self.topic_overrides.get(topic) {
            if let Some(c) = o.output_batch_count {
                out.output_batch_count = c;
            }
            if let Some(p) = o.output_batch_period {
                out.output_batch_period = p;
            }
            if let Some(m) = o.max_in_flight {
                out.max_in_flight = m;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_config_parses_and_validates() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../example_consumoor.yaml");
        let cfg: Config = xatu_common::config::load(&path).unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.kafka.output_batch_count, 10_000);
        assert_eq!(cfg.kafka.commit_interval.get(), Duration::from_secs(5));
        assert!(cfg.clickhouse.fail_on_missing_tables);
    }

    #[test]
    fn unknown_disabled_events_are_rejected() {
        let mut cfg: Config = serde_yaml::from_str(
            "kafka: {brokers: [a], topics: [b], consumerGroup: c}\nclickhouse: {dsn: x}\ndisabledEvents: [NOPE, BEACON_API_ETH_V1_EVENTS_HEAD]",
        )
        .unwrap();
        assert!(cfg.validate().unwrap_err().to_string().contains("NOPE"));
        cfg.disabled_events.pop();
        cfg.disabled_events.pop();
        cfg.validate().unwrap();
    }

    #[test]
    fn unknown_keys_are_rejected_at_every_level() {
        let base = "kafka: {brokers: [a], topics: [b], consumerGroup: c}\nclickhouse: {dsn: x}\n";
        for extra in [
            "bogus: 1",
            "kafka: {brokers: [a], topics: [b], consumerGroup: c, bogus: 1}",
            "kafka: {brokers: [a], topics: [b], consumerGroup: c, topicOverrides: {t: {bogus: 1}}}",
            "kafka: {brokers: [a], topics: [b], consumerGroup: c, sasl: {bogus: 1}}",
            "clickhouse: {dsn: x, chgo: {adaptiveLimiter: {bogus: 1}}}",
            "clickhouse: {dsn: x, tables: {t: {bogus: 1}}}",
            "tracing: {bogus: 1}",
            "tracing: {sampling: {bogus: 1}}",
        ] {
            let mut doc: serde_yaml::Mapping = serde_yaml::from_str(base).unwrap();
            let over: serde_yaml::Mapping = serde_yaml::from_str(extra).unwrap();
            doc.extend(over);
            let err = serde_yaml::from_value::<Config>(serde_yaml::Value::Mapping(doc)).unwrap_err();
            assert!(
                err.to_string().contains("unknown field `bogus`"),
                "{extra}: {err}"
            );
        }
    }

    #[test]
    fn tracing_sampling_rate_is_validated() {
        let cfg: Config = serde_yaml::from_str(
            "kafka: {brokers: [a], topics: [b], consumerGroup: c}\nclickhouse: {dsn: x}\ntracing: {sampling: {rate: 2}}",
        )
        .unwrap();
        assert_eq!(
            cfg.validate().unwrap_err().to_string(),
            "invalid tracing config: sampling.rate must be a finite number between 0 and 1, got 2.000000"
        );
    }

    #[test]
    fn negative_durations_fail_validation_with_go_messages() {
        for (kafka, clickhouse, want) in [
            (
                "topicRefreshInterval: -1s",
                "",
                "kafka: topicRefreshInterval must be >= 0",
            ),
            (
                "topicRefreshInterval: 0s, maxInFlight: 0",
                "",
                "kafka: maxInFlight must be >= 1",
            ),
            (
                "commitInterval: -1s",
                "",
                "kafka: commitInterval must be positive",
            ),
            (
                "topicOverrides: {t: {outputBatchPeriod: -1s}}",
                "",
                "kafka.topicOverrides.t: outputBatchPeriod must be >= 0",
            ),
            (
                "",
                "chgo: {queryTimeout: -1s}",
                "clickhouse.chgo: queryTimeout must be >= 0",
            ),
            (
                "",
                "chgo: {dialTimeout: -1s}",
                "clickhouse.chgo: dialTimeout must be > 0",
            ),
        ] {
            let cfg: Config = serde_yaml::from_str(&format!(
                "kafka: {{brokers: [a], topics: [b], consumerGroup: c, {kafka}}}\nclickhouse: {{dsn: x, {clickhouse}}}"
            ))
            .unwrap();
            assert_eq!(cfg.validate().unwrap_err().to_string(), want);
        }
    }
}
