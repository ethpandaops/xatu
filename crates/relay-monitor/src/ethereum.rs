use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    BeaconNodeHttpClient,
    types::{StateId, ValidatorStatus},
};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use sensitive_url::SensitiveUrl;
use serde::{Deserialize, Serialize};

use xatu_common::duration;
use xatu_ethereum::{beacon, wallclock::Wallclock};

use crate::config::EthereumConfig;

// Lighthouse's `ValidatorData` decodes the key as the BLS or PQ key of the build xatu links, so only
// the fields the relay monitor uses are read, with the key as the beacon node serves it.
#[derive(Deserialize)]
struct ActiveValidators {
    data: Vec<ActiveValidator>,
}

#[derive(Deserialize)]
struct ActiveValidator {
    #[serde(deserialize_with = "quoted_u64")]
    index: u64,
    validator: ActiveValidatorKey,
}

#[derive(Deserialize)]
struct ActiveValidatorKey {
    pubkey: String,
}

fn quoted_u64<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<u64, D::Error> {
    String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
}

#[derive(Debug, Clone)]
pub(crate) struct Validator {
    pub(crate) index: u64,
    pub(crate) pubkey: String,
}

#[derive(Serialize, Deserialize)]
struct SpecSubset {
    #[serde(rename = "SECONDS_PER_SLOT")]
    seconds_per_slot: String,
    #[serde(rename = "SLOTS_PER_EPOCH")]
    slots_per_epoch: String,
}

pub(crate) struct BeaconNode {
    client: BeaconNodeHttpClient,
}

const BEACON_MODULE: &str = "consensus/beacon";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);
const START_TIMEOUT: Duration = Duration::from_secs(300);

impl BeaconNode {
    pub(crate) fn new(config: &EthereumConfig) -> Result<Self> {
        let mut headers = HeaderMap::new();
        for (k, v) in &config.beacon_node_headers {
            headers.insert(HeaderName::from_bytes(k.as_bytes())?, HeaderValue::from_str(v)?);
        }
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .timeout(REQUEST_TIMEOUT)
            .build()?;
        let url = SensitiveUrl::parse(&config.beacon_node_url)
            .map_err(|e| anyhow!("invalid beaconNodeUrl: {e:?}"))?;
        Ok(Self {
            client: beacon::client(url, http, REQUEST_TIMEOUT),
        })
    }

    async fn bootstrap(&self) -> Result<Wallclock> {
        let spec = self
            .client
            .get_config_spec::<SpecSubset>()
            .await
            .map_err(|e| anyhow!("failed to get spec: {e}"))?
            .data;
        let genesis = self
            .client
            .get_beacon_genesis()
            .await
            .map_err(|e| anyhow!("failed to fetch genesis: {e}"))?
            .data;
        let seconds_per_slot: u64 = spec
            .seconds_per_slot
            .parse()
            .context("invalid SECONDS_PER_SLOT")?;
        if seconds_per_slot == 0 {
            bail!("invalid SECONDS_PER_SLOT: 0");
        }
        let slots_per_epoch: u64 = spec.slots_per_epoch.parse().context("invalid SLOTS_PER_EPOCH")?;
        Ok(Wallclock::new(
            genesis.genesis_time,
            Duration::from_secs(seconds_per_slot),
            slots_per_epoch,
        )
        .wrap_overflowing_slots())
    }

    pub(crate) async fn start(&self) -> Result<Arc<Wallclock>> {
        tracing::info!(module = BEACON_MODULE, "Starting beacon...");
        let deadline = Instant::now() + START_TIMEOUT;
        let mut failures = 0u32;
        let wallclock = loop {
            match self.bootstrap().await {
                Ok(w) => break w,
                Err(e) => {
                    failures += 1;
                    let sleep_for = (Duration::from_secs(5) * failures).min(Duration::from_secs(300));
                    tracing::error!(
                        module = BEACON_MODULE,
                        error = format!("{e:#}"),
                        "failed to bootstrap node.. will retry in {}",
                        duration::format(sleep_for)
                    );
                    if Instant::now() + sleep_for > deadline {
                        bail!("beacon node failed to start within timeout: context deadline exceeded");
                    }
                    tokio::time::sleep(sleep_for).await;
                }
            }
        };
        let wallclock = Arc::new(wallclock);
        tracing::info!(
            component = "relaymonitor/ethereum/beacon",
            current_slot = wallclock.current_slot(),
            current_epoch = wallclock.epoch_at(std::time::SystemTime::now()),
            "Beacon chain wallclock initialized"
        );
        tracing::info!(module = BEACON_MODULE, "Beacon started!");
        Ok(wallclock)
    }

    pub(crate) async fn active_validators(&self) -> Result<Vec<Validator>> {
        let mut url = beacon::endpoint(
            &self.client,
            &[
                "eth",
                "v1",
                "beacon",
                "states",
                &StateId::Head.to_string(),
                "validators",
            ],
        )
        .ok_or_else(|| anyhow!("failed to get active validators: invalid beacon node url"))?;
        url.query_pairs_mut()
            .append_pair("status", &ValidatorStatus::ActiveOngoing.to_string());
        let resp: ActiveValidators = self
            .client
            .get_response(url, |b| b)
            .await
            .map_err(|e| anyhow!("failed to get active validators: {e}"))?
            .json()
            .await
            .map_err(|e| anyhow!("failed to get active validators: {e}"))?;
        Ok(resp
            .data
            .into_iter()
            .map(|v| Validator {
                index: v.index,
                pubkey: v.validator.pubkey.to_lowercase(),
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use axum::{Json, Router, routing::get};
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn a_zero_seconds_per_slot_is_rejected_instead_of_panicking() {
        let app = Router::new()
            .route(
                "/eth/v1/config/spec",
                get(|| async { Json(json!({"data": {"SECONDS_PER_SLOT": "0", "SLOTS_PER_EPOCH": "32"}})) }),
            )
            .route(
                "/eth/v1/beacon/genesis",
                get(|| async {
                    Json(json!({"data": {
                        "genesis_time": "1606824023",
                        "genesis_validators_root": format!("0x{}", "00".repeat(32)),
                        "genesis_fork_version": "0x00000000"
                    }}))
                }),
            );
        let node = BeaconNode::new(&EthereumConfig {
            beacon_node_url: crate::testutil::serve(app).await,
            ..Default::default()
        })
        .unwrap();

        let err = node.bootstrap().await.err().unwrap();

        assert_eq!(err.to_string(), "invalid SECONDS_PER_SLOT: 0");
    }
}
