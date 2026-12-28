use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use types::Hash256;
use xatu_ethereum::{beacon, networks};
use xatu_proto::xatu::{BackfillingCheckpointMarker, CannonLocation, CannonType};

use crate::derivers;

/// The key a chain's positions are stored under, in the coordinator's `network_id`.
///
/// Networks can reuse a chain ID, so it only names the known public networks. Every other chain
/// is named by its chain ID, genesis time and genesis validators root. The genesis time tells
/// apart two launches of one network with the same validator keys.
pub(crate) struct ChainKey {
    key: String,
    shared: Option<SharedKey>,
}

/// The bare chain ID, under which Cannon used to store the positions of every chain that has it.
pub(crate) struct SharedKey {
    pub(crate) key: String,
    pub(crate) genesis: SystemTime,
}

impl ChainKey {
    pub(crate) const NONE: Self = Self {
        key: String::new(),
        shared: None,
    };

    pub(crate) fn new(chain_id: u64, genesis_time: u64, genesis_validators_root: Hash256) -> Self {
        let id = chain_id.to_string();
        if beacon::known_network(genesis_validators_root).is_some_and(|(known, _)| known == chain_id) {
            return Self {
                key: id,
                shared: None,
            };
        }
        Self {
            key: format!("{id}-{genesis_time}-{genesis_validators_root:?}"),
            // The bare ID of a known network keeps naming that network's own positions.
            shared: networks::name(chain_id).is_none().then(|| SharedKey {
                key: id,
                genesis: UNIX_EPOCH + Duration::from_secs(genesis_time),
            }),
        }
    }

    pub(crate) fn key(&self) -> &str {
        &self.key
    }

    pub(crate) fn shared(&self) -> Option<&SharedKey> {
        self.shared.as_ref()
    }
}

pub(crate) fn marker(location: &CannonLocation) -> Result<BackfillingCheckpointMarker> {
    let typ = CannonType::try_from(location.r#type)?;
    let Some(spec) = derivers::spec(typ) else {
        bail!("unknown cannon type {}", typ.as_str_name());
    };
    let marker = location.data.as_ref().and_then(spec.marker);
    Ok(marker.unwrap_or(BackfillingCheckpointMarker {
        finalized_epoch: 0,
        backfill_epoch: -1,
    }))
}

pub(crate) fn new_location(
    typ: CannonType,
    network_id: &str,
    finalized: u64,
    backfill: i64,
) -> Result<CannonLocation> {
    let Some(spec) = derivers::spec(typ) else {
        bail!("unknown cannon type {}", typ.as_str_name());
    };
    let marker = Some(BackfillingCheckpointMarker {
        finalized_epoch: finalized,
        backfill_epoch: backfill,
    });
    Ok(CannonLocation {
        network_id: network_id.to_string(),
        r#type: typ as i32,
        data: Some((spec.location)(marker)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_known_network_is_named_by_its_chain_id() {
        let mainnet = networks::by_name("mainnet").unwrap();
        let root = mainnet.genesis_validators_root.parse().unwrap();
        let key = ChainKey::new(1, mainnet.genesis_time, root);
        assert_eq!((key.key(), key.shared().is_none()), ("1", true));

        let other = ChainKey::new(1, 1000, Hash256::repeat_byte(0x11));
        assert_eq!(other.key(), format!("1-1000-0x{}", "11".repeat(32)));
        assert!(other.shared().is_none(), "took over mainnet's positions");

        let devnet = ChainKey::new(7, 1000, Hash256::repeat_byte(0x11));
        let relaunched = ChainKey::new(7, 2000, Hash256::repeat_byte(0x11));
        let other_validators = ChainKey::new(7, 1000, Hash256::repeat_byte(0x22));
        assert_eq!(devnet.shared().unwrap().key, "7");
        assert_ne!(devnet.key(), relaunched.key());
        assert_ne!(devnet.key(), other_validators.key());
    }

    #[test]
    fn location_round_trips_marker() {
        let loc = new_location(CannonType::BeaconApiEthV2BeaconBlock, "1", 10, 5).unwrap();
        let m = marker(&loc).unwrap();
        assert_eq!((m.finalized_epoch, m.backfill_epoch), (10, 5));
        let empty = CannonLocation {
            network_id: "1".into(),
            r#type: CannonType::BeaconApiEthV2BeaconBlock as i32,
            data: None,
        };
        assert_eq!(marker(&empty).unwrap().backfill_epoch, -1);
    }
}
