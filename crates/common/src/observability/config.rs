use std::{collections::BTreeMap, time::Duration};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

/// `tracing.sampling` of every component config.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct SamplingConfig {
    pub rate: f64,
}

impl Default for SamplingConfig {
    fn default() -> Self {
        Self { rate: 0.01 }
    }
}

/// `tracing.retry`: OTLP export retries. The YAML keys are the lowercased field names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct RetryConfig {
    pub enabled: bool,
    #[serde(rename = "initialinterval", with = "crate::duration")]
    pub initial_interval: Duration,
    #[serde(rename = "maxinterval", with = "crate::duration")]
    pub max_interval: Duration,
    #[serde(rename = "maxelapsedtime", with = "crate::duration")]
    pub max_elapsed_time: Duration,
}

/// `tracing.tls`: TLS client settings (lowercased field names). `minversion` and `maxversion` are TLS
/// protocol numbers: 771 (`0x0303`) for TLS 1.2 and 772 (`0x0304`) for TLS 1.3. `servername` is the
/// name the collector's certificate is verified against instead of the endpoint's host.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct TlsConfig {
    #[serde(rename = "insecureskipverify")]
    pub insecure_skip_verify: bool,
    #[serde(rename = "servername")]
    pub server_name: String,
    #[serde(rename = "minversion")]
    pub min_version: u16,
    #[serde(rename = "maxversion")]
    pub max_version: u16,
}

/// The `tracing:` block shared by every component.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct TracingConfig {
    pub enabled: bool,
    pub endpoint: String,
    #[serde(rename = "urlPath")]
    pub url_path: String,
    #[serde(with = "crate::duration")]
    pub timeout: Duration,
    pub compression: bool,
    pub headers: BTreeMap<String, String>,
    pub insecure: bool,
    pub retry: Option<RetryConfig>,
    pub tls: Option<TlsConfig>,
    pub sampling: SamplingConfig,
}

impl Default for TracingConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            endpoint: String::new(),
            url_path: String::new(),
            timeout: Duration::from_secs(15),
            compression: true,
            headers: BTreeMap::new(),
            insecure: false,
            retry: None,
            tls: None,
            sampling: SamplingConfig::default(),
        }
    }
}

impl TracingConfig {
    /// Validates the block; components wrap the error as `invalid tracing config: {e}`.
    pub fn validate(&self) -> Result<()> {
        let r = self.sampling.rate;
        if !r.is_finite() || !(0.0..=1.0).contains(&r) {
            bail!(
                "sampling.rate must be a finite number between 0 and 1, got {}",
                format_rate(r)
            );
        }
        Ok(())
    }
}

/// [`TracingConfig`] for configs that reject unknown fields (consumoor's): an
/// unknown key anywhere in the block is an error, except under `tls`, where
/// TLS client fields this block does not use are accepted and ignored.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct StrictTracingConfig(pub TracingConfig);

impl<'de> Deserialize<'de> for StrictTracingConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut unknown = None;
        let config = serde_ignored::deserialize(deserializer, |path| {
            let path = path
                .to_string()
                .split('.')
                .filter(|segment| *segment != "?")
                .collect::<Vec<_>>()
                .join(".");
            if !path.starts_with("tls.") && unknown.is_none() {
                unknown = Some(path);
            }
        })?;
        match unknown
            .as_deref()
            .map(|path| path.rsplit_once('.').unwrap_or(("", path)))
        {
            Some(("", key)) => Err(serde::de::Error::custom(format!("unknown field `{key}`"))),
            Some((parent, key)) => Err(serde::de::Error::custom(format!(
                "{parent}: unknown field `{key}`"
            ))),
            None => Ok(Self(config)),
        }
    }
}

impl std::ops::Deref for StrictTracingConfig {
    type Target = TracingConfig;

    fn deref(&self) -> &TracingConfig {
        &self.0
    }
}

fn format_rate(v: f64) -> String {
    if v.is_nan() {
        "NaN".into()
    } else if v.is_infinite() {
        if v > 0.0 { "+Inf" } else { "-Inf" }.into()
    } else {
        format!("{v:.6}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_defaults_and_keys() {
        let c: TracingConfig = serde_yaml::from_str("enabled: true\n").unwrap();
        assert_eq!(c.timeout, Duration::from_secs(15));
        assert!(c.compression);
        assert!((c.sampling.rate - 0.01).abs() < f64::EPSILON);
        let c: TracingConfig = serde_yaml::from_str(
            "urlPath: /otlp\nretry:\n  enabled: true\n  initialinterval: 2s\n  maxinterval: 10s\n  maxelapsedtime: 30s\ntls:\n  insecureskipverify: true\n  minversion: 771\nsampling:\n  rate: 0.5\n",
        )
        .unwrap();
        assert_eq!(c.url_path, "/otlp");
        assert_eq!(c.retry.unwrap().max_elapsed_time, Duration::from_secs(30));
        assert!(c.tls.unwrap().insecure_skip_verify);
    }

    #[test]
    fn strict_config_rejects_unknown_keys() {
        let c: StrictTracingConfig =
            serde_yaml::from_str("enabled: true\nsampling:\n  rate: 0.5\ntls:\n  nextprotos: [h2]\n")
                .unwrap();
        assert!(c.enabled);
        assert!((c.sampling.rate - 0.5).abs() < f64::EPSILON);
        for (yaml, want) in [
            ("bogus: 1\n", "unknown field `bogus`"),
            ("sampling:\n  bogus: 1\n", "sampling: unknown field `bogus`"),
            ("retry:\n  bogus: 1\n", "retry: unknown field `bogus`"),
        ] {
            let err = serde_yaml::from_str::<StrictTracingConfig>(yaml)
                .unwrap_err()
                .to_string();
            assert!(err.contains(want), "{err}");
        }
    }

    #[test]
    fn sampling_rate_must_be_between_0_and_1() {
        for (rate, msg) in [
            (1.5, "got 1.500000"),
            (-0.1, "got -0.100000"),
            (f64::NAN, "got NaN"),
            (f64::INFINITY, "got +Inf"),
        ] {
            let c = TracingConfig {
                sampling: SamplingConfig { rate },
                ..TracingConfig::default()
            };
            let err = c.validate().unwrap_err().to_string();
            assert!(err.starts_with("sampling.rate must be a finite number between 0 and 1"));
            assert!(err.ends_with(msg), "{err}");
        }
        assert!(TracingConfig::default().validate().is_ok());
    }
}
