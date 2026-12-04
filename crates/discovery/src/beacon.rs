use std::{
    collections::HashMap,
    str::FromStr,
    sync::RwLock,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow};
use eth2::{
    BeaconNodeHttpClient, Timeouts,
    types::{BlockId, StateId},
};
use sensitive_url::SensitiveUrl;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::config::EthereumConfig;

const FORK_ORDER: &[&str] = &[
    "GENESIS",
    "ALTAIR",
    "BELLATRIX",
    "CAPELLA",
    "DENEB",
    "ELECTRA",
    "FULU",
    "GLOAS",
    "DAISUGI",
];
const FULU_INDEX: usize = 6;
const DAISUGI_INDEX: usize = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ChainStatus {
    pub(crate) fork_digest: [u8; 4],
    pub(crate) finalized_root: [u8; 32],
    pub(crate) finalized_epoch: u64,
    pub(crate) head_root: [u8; 32],
    pub(crate) head_slot: u64,
}

impl ChainStatus {
    pub(crate) fn to_ssz(self) -> Vec<u8> {
        let mut out = Vec::with_capacity(84);
        out.extend_from_slice(&self.fork_digest);
        out.extend_from_slice(&self.finalized_root);
        out.extend_from_slice(&self.finalized_epoch.to_le_bytes());
        out.extend_from_slice(&self.head_root);
        out.extend_from_slice(&self.head_slot.to_le_bytes());
        out
    }

    pub(crate) fn from_ssz(b: &[u8]) -> Option<Self> {
        if b.len() < 84 {
            return None;
        }
        let u64_at = |i: usize| {
            b.get(i..i + 8)
                .and_then(|s| <[u8; 8]>::try_from(s).ok())
                .map(u64::from_le_bytes)
        };
        Some(Self {
            fork_digest: b[0..4].try_into().ok()?,
            finalized_root: b[4..36].try_into().ok()?,
            finalized_epoch: u64_at(36)?,
            head_root: b[44..76].try_into().ok()?,
            head_slot: u64_at(76)?,
        })
    }
}

struct Fork {
    order: usize,
    version: [u8; 4],
    epoch: u64,
}

pub(crate) struct Chain {
    pub(crate) genesis_time: u64,
    pub(crate) seconds_per_slot: u64,
    pub(crate) slots_per_epoch: u64,
    pub(crate) network_id: u64,
    gvr: [u8; 32],
    forks: Vec<Fork>,
    blob_schedule: Vec<(u64, u64)>,
    max_blobs_electra: u64,
}

fn spec_u64(spec: &HashMap<String, Value>, key: &str) -> Option<u64> {
    match spec.get(key)? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

fn spec_str<'a>(spec: &'a HashMap<String, Value>, key: &str) -> Option<&'a str> {
    spec.get(key)?.as_str()
}

fn hex_bytes<const N: usize>(s: &str) -> Option<[u8; N]> {
    hex::decode(s.trim_start_matches("0x")).ok()?.try_into().ok()
}

const KNOWN_NETWORKS: &[(&str, u64, u64)] = &[
    ("0x00000000219ab540356cBB839Cbe05303d7705Fa", 1, 1),
    ("0xff50ed3d0ec03aC01D4C79aAd74928BFF48a7b2b", 5, 5),
    (
        "0x7f02c3e3c98b133055b8b348b2ac625669ed295d",
        11_155_111,
        11_155_111,
    ),
    ("0x4242424242424242424242424242424242424242", 17000, 17000),
    ("0x00000000219ab540356cBB839Cbe05303d7705Fa", 560_048, 560_048),
];

fn derive_network_id(spec: &HashMap<String, Value>) -> u64 {
    let chain_id = spec_u64(spec, "DEPOSIT_CHAIN_ID").unwrap_or(0);
    let address = spec_str(spec, "DEPOSIT_CONTRACT_ADDRESS").unwrap_or_default();
    KNOWN_NETWORKS
        .iter()
        .find(|(a, c, _)| a.eq_ignore_ascii_case(address) && *c == chain_id)
        .map_or(chain_id, |(_, _, id)| *id)
}

impl Chain {
    fn from_spec(spec: &HashMap<String, Value>, genesis_time: u64, gvr: [u8; 32]) -> Result<Self> {
        let mut forks = Vec::new();
        for (order, name) in FORK_ORDER.iter().enumerate() {
            let version = spec_str(spec, &format!("{name}_FORK_VERSION")).and_then(hex_bytes::<4>);
            let epoch = if order == 0 {
                Some(0)
            } else {
                spec_u64(spec, &format!("{name}_FORK_EPOCH"))
            };
            if let (Some(version), Some(epoch)) = (version, epoch) {
                forks.push(Fork {
                    order,
                    version,
                    epoch,
                });
            }
        }
        if forks.is_empty() {
            return Err(anyhow!("spec has no fork versions"));
        }
        let blob_schedule =
            spec.get("BLOB_SCHEDULE")
                .and_then(Value::as_array)
                .map_or_else(Vec::new, |entries| {
                    entries
                        .iter()
                        .filter_map(|e| {
                            let m: HashMap<String, Value> = serde_json::from_value(e.clone()).ok()?;
                            Some((spec_u64(&m, "EPOCH")?, spec_u64(&m, "MAX_BLOBS_PER_BLOCK")?))
                        })
                        .collect()
                });
        Ok(Self {
            genesis_time,
            seconds_per_slot: spec_u64(spec, "SECONDS_PER_SLOT").context("spec missing SECONDS_PER_SLOT")?,
            slots_per_epoch: spec_u64(spec, "SLOTS_PER_EPOCH").context("spec missing SLOTS_PER_EPOCH")?,
            network_id: derive_network_id(spec),
            gvr,
            forks,
            blob_schedule,
            max_blobs_electra: spec_u64(spec, "MAX_BLOBS_PER_BLOCK_ELECTRA").unwrap_or(0),
        })
    }

    pub(crate) fn current_epoch(&self) -> u64 {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        now.saturating_sub(self.genesis_time) / self.seconds_per_slot.max(1) / self.slots_per_epoch.max(1)
    }

    pub(crate) fn slot_start(&self, slot: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(self.genesis_time + slot * self.seconds_per_slot)
    }

    pub(crate) fn epoch_start(&self, epoch: u64) -> SystemTime {
        self.slot_start(epoch * self.slots_per_epoch)
    }

    pub(crate) fn fork_digest(&self, epoch: u64) -> [u8; 4] {
        let current = self
            .forks
            .iter()
            .filter(|f| f.epoch <= epoch)
            .max_by_key(|f| (f.epoch, f.order))
            .unwrap_or(&self.forks[0]);
        let mut leaf = [0u8; 64];
        leaf[..4].copy_from_slice(&current.version);
        leaf[32..].copy_from_slice(&self.gvr);
        let root = Sha256::digest(leaf);
        let mut digest = [root[0], root[1], root[2], root[3]];
        if (FULU_INDEX..DAISUGI_INDEX).contains(&current.order) {
            let (sched_epoch, max_blobs) = self
                .blob_schedule
                .iter()
                .filter(|(e, _)| *e <= epoch)
                .max_by_key(|(e, _)| *e)
                .copied()
                .unwrap_or((0, self.max_blobs_electra));
            let mut params = [0u8; 16];
            params[..8].copy_from_slice(&sched_epoch.to_le_bytes());
            params[8..].copy_from_slice(&max_blobs.to_le_bytes());
            let mask = Sha256::digest(params);
            for (d, m) in digest.iter_mut().zip(mask.iter()) {
                *d ^= m;
            }
        }
        digest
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
        let chain = Chain::from_spec(&spec, genesis.genesis_time, genesis.genesis_validators_root.0)?;
        let beacon = Self {
            client,
            chain,
            status: RwLock::new(ChainStatus::default()),
        };
        beacon.refresh().await?;
        Ok(beacon)
    }

    pub(crate) fn status(&self) -> ChainStatus {
        *self
            .status
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        *self
            .status
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainnet_electra_fork_digest() {
        let spec: HashMap<String, Value> = serde_json::from_str(
            r#"{"SECONDS_PER_SLOT":"12","SLOTS_PER_EPOCH":"32","GENESIS_FORK_VERSION":"0x00000000",
            "ELECTRA_FORK_VERSION":"0x05000000","ELECTRA_FORK_EPOCH":"364032",
            "DEPOSIT_CHAIN_ID":"1","DEPOSIT_CONTRACT_ADDRESS":"0x00000000219ab540356cbb839cbe05303d7705fa"}"#,
        )
        .unwrap();
        let gvr =
            hex_bytes::<32>("0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95").unwrap();
        let chain = Chain::from_spec(&spec, 1_606_824_023, gvr).unwrap();
        assert_eq!(chain.network_id, 1);
        assert_eq!(hex::encode(chain.fork_digest(364_032)), "ad532ceb");
        assert_eq!(hex::encode(chain.fork_digest(0)), "b5303f2a");
    }

    #[test]
    fn daisugi_fork_digest_has_no_blob_parameters() {
        let spec: HashMap<String, Value> = serde_json::from_str(
            r#"{"SECONDS_PER_SLOT":"12","SLOTS_PER_EPOCH":"32","GENESIS_FORK_VERSION":"0x10683924",
            "ELECTRA_FORK_VERSION":"0x60683924","ELECTRA_FORK_EPOCH":"0",
            "FULU_FORK_VERSION":"0x70683924","FULU_FORK_EPOCH":"18446744073709551615",
            "DAISUGI_FORK_VERSION":"0xd0683924","DAISUGI_FORK_EPOCH":"10",
            "MAX_BLOBS_PER_BLOCK_ELECTRA":"9","BLOB_SCHEDULE":[],"DEPOSIT_CHAIN_ID":"701563864"}"#,
        )
        .unwrap();
        let gvr =
            hex_bytes::<32>("0xbb8095d1b2aadfbc87d5981cd3783ce5e4cbb85e81de5a557593ac64c12eba98").unwrap();
        let chain = Chain::from_spec(&spec, 1_795_014_000, gvr).unwrap();
        assert_eq!(hex::encode(chain.fork_digest(9)), "b8f7097b");
        assert_eq!(hex::encode(chain.fork_digest(10)), "9c14ff73");
    }
}
