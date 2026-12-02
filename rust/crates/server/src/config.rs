use std::{collections::BTreeMap, time::Duration};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::{
    auth::{GroupConfig, UserConfig},
    coordinator, geoip, http_ingester, ingest, persistence, store,
};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub addr: String,
    pub pre_stop_sleep_seconds: u64,
    pub metrics_addr: String,
    pub pprof_addr: Option<String>,
    #[serde(rename = "logging")]
    pub logging_level: String,
    pub grpc_reflection: bool,
    #[serde(rename = "keepAlive")]
    pub keepalive_params: Option<KeepaliveParams>,
    pub ntp_server: String,
    pub persistence: persistence::Config,
    pub store: store::Config,
    pub geoip: geoip::Config,
    pub services: Services,
    pub http_ingester: http_ingester::Config,
    pub tracing: xatu_common::observability::TracingConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            addr: ":8080".into(),
            pre_stop_sleep_seconds: 0,
            metrics_addr: ":9090".into(),
            pprof_addr: None,
            logging_level: "info".into(),
            grpc_reflection: false,
            keepalive_params: Some(KeepaliveParams::default()),
            ntp_server: "time.google.com".into(),
            persistence: persistence::Config::default(),
            store: store::Config::default(),
            geoip: geoip::Config::default(),
            services: Services::default(),
            http_ingester: http_ingester::Config::default(),
            tracing: xatu_common::observability::TracingConfig::default(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Services {
    pub event_ingester: ingest::Config,
    pub coordinator: coordinator::Config,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeepaliveParams {
    pub enabled: Option<bool>,
    #[serde(with = "xatu_common::duration::option")]
    pub max_connection_idle: Option<Duration>,
    #[serde(with = "xatu_common::duration::option")]
    pub max_connection_age: Option<Duration>,
    #[serde(with = "xatu_common::duration::option")]
    pub max_connection_age_grace: Option<Duration>,
    #[serde(with = "xatu_common::duration::option")]
    pub time: Option<Duration>,
    #[serde(with = "xatu_common::duration::option")]
    pub timeout: Option<Duration>,
}

impl Default for KeepaliveParams {
    fn default() -> Self {
        Self {
            enabled: Some(true),
            max_connection_idle: None,
            max_connection_age: None,
            max_connection_age_grace: None,
            time: None,
            timeout: None,
        }
    }
}

fn go_duration(duration: Duration) -> String {
    fn frac(nanos: u128, unit: u128) -> String {
        let (whole, rem) = (nanos / unit, nanos % unit);
        if rem == 0 {
            return whole.to_string();
        }
        let width = unit.to_string().len() - 1;
        format!("{whole}.{rem:0width$}").trim_end_matches('0').to_string()
    }
    let nanos = duration.as_nanos();
    match nanos {
        0 => "0s".into(),
        1..1_000 => format!("{nanos}ns"),
        1_000..1_000_000 => format!("{}µs", frac(nanos, 1_000)),
        1_000_000..1_000_000_000 => format!("{}ms", frac(nanos, 1_000_000)),
        _ => {
            let total_secs = nanos / 1_000_000_000;
            let secs = format!("{}s", frac(nanos % 60_000_000_000, 1_000_000_000));
            match (total_secs / 3600, total_secs / 60 % 60) {
                (0, 0) => secs,
                (0, minutes) => format!("{minutes}m{secs}"),
                (hours, minutes) => format!("{hours}h{minutes}m{secs}"),
            }
        }
    }
}

impl KeepaliveParams {
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        let mut push = |name: &str, v: Option<Duration>| {
            if let Some(v) = v {
                parts.push(format!("{name}: {}", go_duration(v)));
            }
        };
        push("time", self.time);
        push("timeout", self.timeout);
        push("max_connection_idle", self.max_connection_idle);
        push("max_connection_age", self.max_connection_age);
        push("max_connection_age_grace", self.max_connection_age_grace);
        parts.join(", ")
    }
}

/// CLI and environment overrides, mirroring `cmd/server.go`. As in Go, the
/// coordinator auth secret override is accepted but never enables coordinator auth.
#[derive(Debug, Clone, Default)]
pub struct Override {
    pub basic_auth_username: String,
    pub basic_auth_password: String,
    pub coordinator_auth_secret: Option<String>,
    pub metrics_addr: Option<String>,
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if !self.services.event_ingester.enabled && !self.services.coordinator.enabled {
            bail!("no services configured");
        }
        self.services.event_ingester.validate()?;
        self.services.coordinator.validate()?;
        if let Some(k) = &self.keepalive_params
            && let Some(t) = k.time
            && t < Duration::from_secs(1)
        {
            bail!("time must be at least 1 second, got {t:?}");
        }
        self.persistence.validate()?;
        self.store.validate()?;
        self.geoip.validate()?;
        self.tracing.validate()?;
        self.http_ingester.validate()?;
        Ok(())
    }

    pub fn apply_overrides(&mut self, o: &Override) -> Result<()> {
        if !o.basic_auth_username.is_empty() || !o.basic_auth_password.is_empty() {
            tracing::info!("Enabling event ingester basic authentication via override");
            if o.basic_auth_password.is_empty() {
                return Err(anyhow!(
                    "invalid basic auth override configuration: password is required"
                ));
            }
            if o.basic_auth_username.is_empty() {
                return Err(anyhow!(
                    "invalid basic auth override configuration: username is required"
                ));
            }
            let auth = &mut self.services.event_ingester.authorization;
            auth.enabled = true;
            let mut users = BTreeMap::new();
            users.insert(
                o.basic_auth_username.clone(),
                UserConfig {
                    password: o.basic_auth_password.clone(),
                    event_filter: None,
                },
            );
            auth.groups = BTreeMap::from([(
                "simple".to_string(),
                GroupConfig {
                    users,
                    ..Default::default()
                },
            )]);
        }
        if let Some(addr) = &o.metrics_addr {
            tracing::info!(address = %addr, "Overriding metrics address");
            self.metrics_addr.clone_from(addr);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keepalive_params_render_like_go() {
        let k: KeepaliveParams = serde_yaml::from_str(
            "time: 10s\ntimeout: 1500ms\nmaxConnectionAge: 1h30m\nmaxConnectionAgeGrace: 90s",
        )
        .unwrap();
        assert_eq!(
            k.describe(),
            "time: 10s, timeout: 1.5s, max_connection_age: 1h30m0s, max_connection_age_grace: 1m30s"
        );
    }

    #[test]
    fn example_config_parses_with_go_defaults() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../example_server.yaml");
        let cfg: Config = xatu_common::config::load(&path).unwrap();
        assert_eq!(cfg.addr, ":8080");
        assert!(cfg.services.event_ingester.enabled);
        assert_eq!(cfg.services.event_ingester.outputs.len(), 1);
        assert_eq!(cfg.keepalive_params.as_ref().unwrap().enabled, Some(true));
        cfg.validate_ok();
    }

    impl Config {
        fn validate_ok(&self) {
            self.validate().unwrap();
        }
    }
}
