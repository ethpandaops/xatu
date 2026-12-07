use std::{collections::HashMap, hash::BuildHasher, str::FromStr, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{BeaconNodeHttpClient, Timeouts, types::Hash256};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use sensitive_url::SensitiveUrl;
use serde_json::Value;

/// The headers sent with every request to a beacon node.
pub fn headers<S: BuildHasher>(headers: &HashMap<String, String, S>) -> Result<HeaderMap> {
    let mut map = HeaderMap::new();
    for (k, v) in headers {
        map.insert(
            HeaderName::from_str(k).context("invalid beacon node header name")?,
            HeaderValue::from_str(v).context("invalid beacon node header value")?,
        );
    }
    Ok(map)
}

pub fn parse_address(address: &str) -> Result<SensitiveUrl> {
    SensitiveUrl::parse(address).map_err(|e| anyhow!("invalid beacon node address: {e:?}"))
}

/// A beacon API client sending its requests through `http`, every request
/// timing out after `timeout`.
pub fn client(url: SensitiveUrl, http: reqwest::Client, timeout: Duration) -> BeaconNodeHttpClient {
    BeaconNodeHttpClient::from_components(url, http, Timeouts::set_all(timeout))
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a map_err adapter for eth2::Error, which is not std::error::Error"
)]
pub fn error(e: eth2::Error) -> anyhow::Error {
    anyhow!("{e}")
}

/// Whether the beacon node answered with one of the HTTP status `codes`.
pub fn is_status(e: &eth2::Error, codes: &[u16]) -> bool {
    e.status().is_some_and(|s| codes.contains(&s.as_u16()))
}

/// The URL of the beacon API endpoint at the `path` segments under the client's base URL, or `None`
/// when the base URL cannot take path segments.
pub fn endpoint(client: &BeaconNodeHttpClient, path: &[&str]) -> Option<reqwest::Url> {
    let mut url = client.server().expose_full().clone();
    url.path_segments_mut().ok()?.pop_if_empty().extend(path);
    Some(url)
}

/// The `Eth-Consensus-Version` header of a beacon API response, or an empty string without one.
pub fn consensus_version(response: &reqwest::Response) -> String {
    response
        .headers()
        .get("Eth-Consensus-Version")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

/// Whether a beacon API response body is SSZ rather than JSON.
pub fn is_ssz(response: &reqwest::Response) -> bool {
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/octet-stream"))
}

/// The value of `key` in a `/eth/v1/config/spec` response, given as a decimal
/// string or a JSON number.
pub fn spec_u64<S: BuildHasher>(spec: &HashMap<String, Value, S>, key: &str) -> Option<u64> {
    match spec.get(key)? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

/// The slot timing and deposit chain of a `/eth/v1/config/spec` response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainConfig {
    pub slot_duration: Duration,
    pub slots_per_epoch: u64,
    pub deposit_chain_id: u64,
}

impl ChainConfig {
    /// The slot duration is `SECONDS_PER_SLOT`, or `SLOT_DURATION_MS` when the
    /// spec has no `SECONDS_PER_SLOT`. A missing `DEPOSIT_CHAIN_ID` is 0.
    pub fn from_spec(spec: &HashMap<String, Value>) -> Result<Self> {
        let slot_duration = spec_u64(spec, "SECONDS_PER_SLOT")
            .map(Duration::from_secs)
            .or_else(|| spec_u64(spec, "SLOT_DURATION_MS").map(Duration::from_millis))
            .ok_or_else(|| anyhow!("spec has no SECONDS_PER_SLOT"))?;
        if slot_duration.is_zero() {
            bail!("spec has a slot duration of 0");
        }
        let slots_per_epoch =
            spec_u64(spec, "SLOTS_PER_EPOCH").ok_or_else(|| anyhow!("spec has no SLOTS_PER_EPOCH"))?;
        Ok(Self {
            slot_duration,
            slots_per_epoch,
            deposit_chain_id: spec_u64(spec, "DEPOSIT_CHAIN_ID").unwrap_or_default(),
        })
    }
}

/// The chain id and name of the known network with this genesis validators root.
pub fn known_network(genesis_validators_root: Hash256) -> Option<(u64, &'static str)> {
    crate::networks::from_genesis_root(&format!("{genesis_validators_root:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(pairs: &[(&str, &str)]) -> HashMap<String, Value> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), Value::String((*v).to_string())))
            .collect()
    }

    #[test]
    fn a_zero_slot_duration_is_a_spec_error() {
        for zero in [
            spec(&[("SECONDS_PER_SLOT", "0"), ("SLOTS_PER_EPOCH", "32")]),
            spec(&[("SLOT_DURATION_MS", "0"), ("SLOTS_PER_EPOCH", "32")]),
        ] {
            let err = ChainConfig::from_spec(&zero).unwrap_err();
            assert_eq!(err.to_string(), "spec has a slot duration of 0");
        }
        let one_ms =
            ChainConfig::from_spec(&spec(&[("SLOT_DURATION_MS", "1"), ("SLOTS_PER_EPOCH", "32")])).unwrap();
        assert_eq!(one_ms.slot_duration, Duration::from_millis(1));
    }
}
