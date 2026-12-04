use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use xatu_common::duration::{self, Signed};

fn d(s: &str) -> Duration {
    duration::parse(s).unwrap_or_default()
}

fn sd(s: &str) -> Signed {
    d(s).into()
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TlsConfig {
    pub enabled: bool,
    pub ca_file: String,
    pub cert_file: String,
    pub key_file: String,
    pub insecure_skip_verify: bool,
}

impl TlsConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        if self.cert_file.is_empty() != self.key_file.is_empty() {
            bail!("tls: certFile and keyFile must both be set or both be empty");
        }
        for (label, path) in [
            ("caFile", &self.ca_file),
            ("certFile", &self.cert_file),
            ("keyFile", &self.key_file),
        ] {
            if !path.is_empty()
                && let Err(e) = std::fs::metadata(path)
            {
                bail!("tls: {label} {path:?}: {e}");
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TableConfig {
    pub skip_flatten_errors: bool,
    pub insert_settings: BTreeMap<String, serde_yaml::Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct AdaptiveLimiterConfig {
    pub enabled: bool,
    pub min_limit: u64,
    pub max_limit: u64,
    pub initial_limit: u64,
    pub queue_initial_rejection_factor: f64,
    pub queue_max_rejection_factor: f64,
}

impl Default for AdaptiveLimiterConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            min_limit: 1,
            max_limit: 50,
            initial_limit: 8,
            queue_initial_rejection_factor: 2.0,
            queue_max_rejection_factor: 3.0,
        }
    }
}

impl AdaptiveLimiterConfig {
    pub fn validate(&self) -> Result<()> {
        if !self.enabled {
            return Ok(());
        }
        let p = "clickhouse.writer.adaptiveLimiter";
        if self.min_limit == 0 {
            bail!("{p}: minLimit must be > 0");
        }
        if self.max_limit == 0 {
            bail!("{p}: maxLimit must be > 0");
        }
        if self.min_limit > self.max_limit {
            bail!("{p}: minLimit must be <= maxLimit");
        }
        if self.initial_limit < self.min_limit || self.initial_limit > self.max_limit {
            bail!("{p}: initialLimit must be between minLimit and maxLimit");
        }
        if self.queue_initial_rejection_factor <= 0.0 {
            bail!("{p}: queueInitialRejectionFactor must be > 0");
        }
        if self.queue_max_rejection_factor <= 0.0 {
            bail!("{p}: queueMaxRejectionFactor must be > 0");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct WriterConfig {
    pub dial_timeout: Signed,
    pub read_timeout: Signed,
    pub query_timeout: Signed,
    pub max_retries: i64,
    pub retry_base_delay: Signed,
    pub retry_max_delay: Signed,
    pub max_conns: i64,
    pub min_conns: i64,
    pub conn_max_lifetime: Signed,
    pub conn_max_idle_time: Signed,
    pub health_check_period: Signed,
    pub pool_metrics_interval: Signed,
    pub group_retry_max_attempts: i64,
    pub group_retry_base_delay: Signed,
    pub group_retry_max_delay: Signed,
    pub adaptive_limiter: AdaptiveLimiterConfig,
}

impl Default for WriterConfig {
    fn default() -> Self {
        Self {
            dial_timeout: sd("5s"),
            read_timeout: sd("30s"),
            query_timeout: sd("30s"),
            max_retries: 3,
            retry_base_delay: sd("100ms"),
            retry_max_delay: sd("2s"),
            max_conns: 64,
            min_conns: 1,
            conn_max_lifetime: sd("1h"),
            conn_max_idle_time: sd("10m"),
            health_check_period: sd("30s"),
            pool_metrics_interval: sd("15s"),
            group_retry_max_attempts: 0,
            group_retry_base_delay: sd("1s"),
            group_retry_max_delay: sd("30s"),
            adaptive_limiter: AdaptiveLimiterConfig::default(),
        }
    }
}

impl WriterConfig {
    pub fn validate(&self) -> Result<()> {
        let p = "clickhouse.writer";
        if self.dial_timeout.get().is_zero() {
            bail!("{p}: dialTimeout must be > 0");
        }
        if self.read_timeout.get().is_zero() {
            bail!("{p}: readTimeout must be > 0");
        }
        if self.query_timeout.is_negative() {
            bail!("{p}: queryTimeout must be >= 0");
        }
        if self.max_retries < 0 {
            bail!("{p}: maxRetries must be >= 0");
        }
        if self.retry_base_delay.get().is_zero() {
            bail!("{p}: retryBaseDelay must be > 0");
        }
        if self.retry_max_delay.get().is_zero() {
            bail!("{p}: retryMaxDelay must be > 0");
        }
        if self.max_conns <= 0 {
            bail!("{p}: maxConns must be > 0");
        }
        if self.min_conns < 0 {
            bail!("{p}: minConns must be >= 0");
        }
        if self.min_conns > self.max_conns {
            bail!("{p}: minConns must be <= maxConns");
        }
        if self.conn_max_lifetime.get().is_zero() {
            bail!("{p}: connMaxLifetime must be > 0");
        }
        if self.conn_max_idle_time.get().is_zero() {
            bail!("{p}: connMaxIdleTime must be > 0");
        }
        if self.health_check_period.get().is_zero() {
            bail!("{p}: healthCheckPeriod must be > 0");
        }
        if self.pool_metrics_interval.is_negative() {
            bail!("{p}: poolMetricsInterval must be >= 0");
        }
        if self.group_retry_max_attempts < 0 {
            bail!("{p}: groupRetryMaxAttempts must be >= 0 (0 means no limit)");
        }
        self.adaptive_limiter.validate()
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct ClickHouseConfig {
    pub dsn: String,
    pub tls: TlsConfig,
    pub table_suffix: String,
    pub fail_on_missing_tables: bool,
    pub defaults: TableConfig,
    pub tables: BTreeMap<String, TableConfig>,
    #[serde(alias = "chgo")]
    pub writer: WriterConfig,
}

impl Default for ClickHouseConfig {
    fn default() -> Self {
        Self {
            dsn: String::new(),
            tls: TlsConfig::default(),
            table_suffix: String::new(),
            fail_on_missing_tables: true,
            defaults: TableConfig::default(),
            tables: BTreeMap::new(),
            writer: WriterConfig::default(),
        }
    }
}

fn valid_setting_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn validate_insert_settings(settings: &BTreeMap<String, serde_yaml::Value>, path: &str) -> Result<()> {
    for (name, value) in settings {
        if !valid_setting_name(name) {
            bail!("{path}: invalid setting name {name:?} (must match [A-Za-z_][A-Za-z0-9_]*)");
        }
        if !matches!(
            value,
            serde_yaml::Value::String(_) | serde_yaml::Value::Bool(_) | serde_yaml::Value::Number(_)
        ) {
            bail!("{path}.{name}: unsupported value type");
        }
    }
    Ok(())
}

pub fn setting_value(value: &serde_yaml::Value) -> String {
    match value {
        serde_yaml::Value::String(s) => s.clone(),
        serde_yaml::Value::Bool(b) => if *b { "1" } else { "0" }.to_string(),
        serde_yaml::Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

impl ClickHouseConfig {
    pub fn validate(&self) -> Result<()> {
        if self.dsn.is_empty() {
            bail!("clickhouse: dsn is required");
        }
        self.tls
            .validate()
            .map_err(|e| anyhow::anyhow!("clickhouse.{e}"))?;
        self.writer.validate()?;
        validate_insert_settings(
            &self.defaults.insert_settings,
            "clickhouse.defaults.insertSettings",
        )?;
        for (table, o) in &self.tables {
            validate_insert_settings(
                &o.insert_settings,
                &format!("clickhouse.tables.{table}.insertSettings"),
            )?;
        }
        Ok(())
    }

    pub fn table_config_for(&self, table: &str) -> TableConfig {
        let mut cfg = self.defaults.clone();
        if let Some(o) = self.tables.get(table) {
            cfg.skip_flatten_errors = cfg.skip_flatten_errors || o.skip_flatten_errors;
            for (k, v) in &o.insert_settings {
                cfg.insert_settings.insert(k.clone(), v.clone());
            }
        }
        if table.starts_with("canonical_") {
            cfg.insert_settings
                .entry("insert_quorum".into())
                .or_insert_with(|| serde_yaml::Value::String("auto".into()));
            cfg.insert_settings
                .entry("distributed_foreground_insert".into())
                .or_insert_with(|| serde_yaml::Value::Number(1.into()));
        }
        cfg
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_writer_block_reads_from_writer_or_its_former_key_chgo_but_not_both() {
        let block = "{queryTimeout: 7s, maxConns: 3, adaptiveLimiter: {enabled: false}}";
        let load = |yaml: String| -> Result<serde_json::Value, String> {
            let direct = serde_yaml::from_str::<ClickHouseConfig>(&yaml)
                .map(|c| serde_json::to_value(c.writer).unwrap());
            let sink = serde_yaml::from_str::<crate::sink::SinkConfig>(&yaml)
                .map(|c| serde_json::to_value(c.clickhouse.writer).unwrap());
            match (direct, sink) {
                (Ok(direct), Ok(sink)) => {
                    assert_eq!(direct, sink, "{yaml}");
                    Ok(direct)
                }
                (Err(direct), Err(sink)) => Err(format!("{direct} | {sink}")),
                other => {
                    panic!("the clickhouse config and the clickhouse output disagree on {yaml}: {other:?}")
                }
            }
        };

        let writer = load(format!("dsn: h\nwriter: {block}")).unwrap();
        let chgo = load(format!("dsn: h\nchgo: {block}")).unwrap();
        let both = load(format!("dsn: h\nwriter: {block}\nchgo: {block}"));

        assert_eq!(writer, chgo);
        assert_eq!(writer["queryTimeout"], serde_json::to_value(sd("7s")).unwrap());
        assert_eq!(writer["maxConns"], 3);
        assert!(
            both.as_ref()
                .is_err_and(|e| e.matches("duplicate field `writer`").count() == 2),
            "{both:?}"
        );
    }

    #[test]
    fn canonical_tables_get_quorum_defaults() {
        let cfg = ClickHouseConfig::default();
        let t = cfg.table_config_for("canonical_beacon_block");
        assert_eq!(setting_value(&t.insert_settings["insert_quorum"]), "auto");
        assert!(
            cfg.table_config_for("beacon_api_eth_v1_events_head")
                .insert_settings
                .is_empty()
        );
    }
}
