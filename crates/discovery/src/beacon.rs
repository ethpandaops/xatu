use std::{
    collections::HashMap,
    str::FromStr,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    BeaconNodeHttpClient, Timeouts,
    types::{BlockId, StateId},
};
use parking_lot::RwLock;
use sensitive_url::SensitiveUrl;
use serde_json::Value;
use ssz::Decode;
use ssz_derive::{Decode, Encode};
use types::{ChainSpec, Config, Epoch, EthSpecId, GnosisEthSpec, Hash256, MainnetEthSpec, MinimalEthSpec};

use crate::config::EthereumConfig;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Encode, Decode)]
pub(crate) struct ChainStatus {
    pub(crate) fork_digest: [u8; 4],
    pub(crate) finalized_root: [u8; 32],
    pub(crate) finalized_epoch: u64,
    pub(crate) head_root: [u8; 32],
    pub(crate) head_slot: u64,
}

impl ChainStatus {
    // A status/2 response appends `earliest_available_slot`; only the status/1 fields are read.
    pub(crate) fn from_ssz(b: &[u8]) -> Option<Self> {
        Self::from_ssz_bytes(b.get(..<Self as Decode>::ssz_fixed_len())?).ok()
    }
}

fn spec_u64(spec: &HashMap<String, Value>, key: &str) -> Option<u64> {
    match spec.get(key)? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

pub(crate) struct Chain {
    pub(crate) genesis_time: u64,
    pub(crate) seconds_per_slot: u64,
    pub(crate) slots_per_epoch: u64,
    pub(crate) network_id: u64,
    gvr: Hash256,
    spec: ChainSpec,
}

pub(crate) fn chain_spec(mut config: Config) -> Result<ChainSpec> {
    if config.preset_base.is_empty() {
        config.preset_base = EthSpecId::Mainnet.to_string();
    }
    let spec = match config.eth_spec_id() {
        Some(EthSpecId::Minimal) => config.apply_to_chain_spec::<MinimalEthSpec>(&ChainSpec::minimal()),
        Some(EthSpecId::Gnosis) => config.apply_to_chain_spec::<GnosisEthSpec>(&ChainSpec::gnosis()),
        Some(EthSpecId::Mainnet) => config.apply_to_chain_spec::<MainnetEthSpec>(&ChainSpec::mainnet()),
        None => None,
    }
    .ok_or_else(|| anyhow!("unsupported preset {:?}", config.preset_base))?;
    if spec.fulu_fork_epoch.is_some() && spec.electra_fork_epoch.is_none() {
        bail!("FULU_FORK_EPOCH is set without ELECTRA_FORK_EPOCH");
    }
    Ok(spec)
}

impl Chain {
    fn from_spec(spec: &HashMap<String, Value>, genesis_time: u64, gvr: Hash256) -> Result<Self> {
        let config: Config = serde_json::from_value(Value::Object(
            spec.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        ))
        .context("failed to parse spec")?;
        Ok(Self {
            genesis_time,
            seconds_per_slot: spec_u64(spec, "SECONDS_PER_SLOT").context("spec missing SECONDS_PER_SLOT")?,
            slots_per_epoch: spec_u64(spec, "SLOTS_PER_EPOCH").context("spec missing SLOTS_PER_EPOCH")?,
            network_id: spec_u64(spec, "DEPOSIT_CHAIN_ID").unwrap_or(0),
            gvr,
            spec: chain_spec(config)?,
        })
    }

    pub(crate) fn current_epoch(&self) -> u64 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        now.saturating_sub(self.genesis_time) / self.seconds_per_slot.max(1) / self.slots_per_epoch.max(1)
    }

    pub(crate) fn slot_start(&self, slot: u64) -> Option<SystemTime> {
        let secs = self
            .genesis_time
            .saturating_add(slot.saturating_mul(self.seconds_per_slot));
        UNIX_EPOCH.checked_add(Duration::from_secs(secs))
    }

    pub(crate) fn epoch_start(&self, epoch: u64) -> Option<SystemTime> {
        self.slot_start(epoch.saturating_mul(self.slots_per_epoch))
    }

    pub(crate) fn fork_digest(&self, epoch: u64) -> [u8; 4] {
        self.spec.compute_fork_digest(self.gvr, Epoch::new(epoch))
    }
}

pub(crate) struct Beacon {
    client: BeaconNodeHttpClient,
    pub(crate) chain: Chain,
    status: RwLock<ChainStatus>,
}

impl Beacon {
    pub(crate) async fn connect(cfg: &EthereumConfig) -> Result<Self> {
        let mut headers = reqwest::header::HeaderMap::new();
        for (k, v) in &cfg.beacon_node_headers {
            headers.insert(
                reqwest::header::HeaderName::from_str(k).context("invalid beacon node header name")?,
                reqwest::header::HeaderValue::from_str(v).context("invalid beacon node header value")?,
            );
        }
        let http = reqwest::Client::builder().default_headers(headers).build()?;
        let url = SensitiveUrl::parse(&cfg.beacon_node_address)
            .map_err(|e| anyhow!("invalid beacon node address: {e:?}"))?;
        let client =
            BeaconNodeHttpClient::from_components(url, http, Timeouts::set_all(Duration::from_secs(30)));
        let genesis = client
            .get_beacon_genesis()
            .await
            .map_err(|e| anyhow!("failed to fetch genesis: {e}"))?
            .data;
        let spec: HashMap<String, Value> = client
            .get_config_spec()
            .await
            .map_err(|e| anyhow!("failed to fetch spec: {e}"))?
            .data;
        let chain = Chain::from_spec(&spec, genesis.genesis_time, genesis.genesis_validators_root)?;
        let beacon = Self {
            client,
            chain,
            status: RwLock::new(ChainStatus::default()),
        };
        beacon.refresh().await?;
        Ok(beacon)
    }

    pub(crate) fn status(&self) -> ChainStatus {
        *self.status.read()
    }

    pub(crate) async fn refresh(&self) -> Result<()> {
        let finality = self
            .client
            .get_beacon_states_finality_checkpoints(StateId::Head)
            .await
            .map_err(|e| anyhow!("failed to fetch finality: {e}"))?
            .ok_or_else(|| anyhow!("failed to fetch finality: not found"))?
            .data;
        let header = self
            .client
            .get_beacon_headers_block_id(BlockId::Head)
            .await
            .map_err(|e| anyhow!("failed to fetch block headers: {e}"))?
            .ok_or_else(|| anyhow!("failed to fetch block headers: not found"))?
            .data;
        let status = ChainStatus {
            fork_digest: self.chain.fork_digest(self.chain.current_epoch()),
            finalized_root: finality.finalized.root.0,
            finalized_epoch: finality.finalized.epoch.as_u64(),
            head_root: header.root.0,
            head_slot: header.header.message.slot.as_u64(),
        };
        *self.status.write() = status;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn mainnet_spec() -> HashMap<String, Value> {
        serde_json::from_value(serde_json::json!({
            "PRESET_BASE": "mainnet",
            "SECONDS_PER_SLOT": "12",
            "SLOTS_PER_EPOCH": "32",
            "MIN_GENESIS_ACTIVE_VALIDATOR_COUNT": "16384",
            "MIN_GENESIS_TIME": "1606824000",
            "GENESIS_DELAY": "604800",
            "GENESIS_FORK_VERSION": "0x00000000",
            "ALTAIR_FORK_VERSION": "0x01000000",
            "ALTAIR_FORK_EPOCH": "74240",
            "BELLATRIX_FORK_VERSION": "0x02000000",
            "BELLATRIX_FORK_EPOCH": "144896",
            "CAPELLA_FORK_VERSION": "0x03000000",
            "CAPELLA_FORK_EPOCH": "194048",
            "DENEB_FORK_VERSION": "0x04000000",
            "DENEB_FORK_EPOCH": "269568",
            "ELECTRA_FORK_VERSION": "0x05000000",
            "ELECTRA_FORK_EPOCH": "364032",
            "FULU_FORK_VERSION": "0x06000000",
            "FULU_FORK_EPOCH": "411392",
            "GLOAS_FORK_VERSION": "0x07000000",
            "GLOAS_FORK_EPOCH": "18446744073709551615",
            "MAX_BLOBS_PER_BLOCK_ELECTRA": "9",
            "BLOB_SCHEDULE": [
                {"EPOCH": "412672", "MAX_BLOBS_PER_BLOCK": "15"},
                {"EPOCH": "419072", "MAX_BLOBS_PER_BLOCK": "21"},
            ],
            "SECONDS_PER_ETH1_BLOCK": "14",
            "ETH1_FOLLOW_DISTANCE": "2048",
            "MIN_VALIDATOR_WITHDRAWABILITY_DELAY": "256",
            "SHARD_COMMITTEE_PERIOD": "256",
            "INACTIVITY_SCORE_BIAS": "4",
            "INACTIVITY_SCORE_RECOVERY_RATE": "16",
            "EJECTION_BALANCE": "16000000000",
            "MIN_PER_EPOCH_CHURN_LIMIT": "4",
            "CHURN_LIMIT_QUOTIENT": "65536",
            "PROPOSER_SCORE_BOOST": "40",
            "DEPOSIT_CHAIN_ID": "1",
            "DEPOSIT_NETWORK_ID": "1",
            "DEPOSIT_CONTRACT_ADDRESS": "0x00000000219ab540356cbb839cbe05303d7705fa",
        }))
        .unwrap()
    }

    #[test]
    fn mainnet_fork_digests_follow_forks_and_blob_schedule() {
        let gvr: Hash256 = "0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95"
            .parse()
            .unwrap();
        let chain = Chain::from_spec(&mainnet_spec(), 1_606_824_023, gvr).unwrap();
        assert_eq!(chain.network_id, 1);
        let digest = |epoch| hex::encode(chain.fork_digest(epoch));
        assert_eq!(digest(0), "b5303f2a");
        assert_eq!(digest(364_032), "ad532ceb");
        assert_eq!(digest(411_392), "cc2c5cdb");
        assert_eq!(digest(412_671), "cc2c5cdb");
        assert_eq!(digest(412_672), "cb0d1acc");
        assert_eq!(digest(419_072), "8c9f62fe");
    }

    #[test]
    fn slot_and_epoch_starts_beyond_the_clock_have_no_time() {
        let chain = Chain::from_spec(&mainnet_spec(), 1_606_824_023, Hash256::ZERO).unwrap();
        assert_eq!(
            chain.slot_start(10),
            Some(UNIX_EPOCH + Duration::from_secs(1_606_824_143))
        );
        assert_eq!(
            chain.epoch_start(2),
            Some(UNIX_EPOCH + Duration::from_secs(1_606_824_791))
        );
        assert_eq!(chain.slot_start(1 << 60), None);
        assert_eq!(chain.slot_start(u64::MAX), None);
        assert_eq!(chain.epoch_start(1 << 60), None);
    }
}
