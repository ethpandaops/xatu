#![expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use uuid::Uuid;
use xatu_proto::xatu::{
    BlockIdentifier, ClientMeta, DecoratedEvent, EpochV2, Event, Meta, SlotV2, client_meta::AdditionalData,
    decorated_event::Data, event::Name,
};

use crate::{
    beacon::{BeaconNode, Block},
    convert::root,
    util::{now, ts, u64v},
};

pub(crate) struct Ctx {
    pub(crate) beacon: Arc<BeaconNode>,
    base_meta: ClientMeta,
    clock_drift_ms: Arc<AtomicI64>,
}

impl Ctx {
    pub(crate) fn new(
        beacon: Arc<BeaconNode>,
        base_meta: ClientMeta,
        clock_drift_ms: Arc<AtomicI64>,
    ) -> Self {
        Self {
            beacon,
            base_meta,
            clock_drift_ms,
        }
    }

    /// The client meta of an event created now: `base_meta` with the latest NTP clock drift and
    /// beacon node version.
    pub(crate) fn client_meta(&self) -> ClientMeta {
        let mut meta = self.base_meta.clone();
        meta.clock_drift = self.clock_drift_ms.load(Ordering::Relaxed) as u64;
        if let Some(consensus) = meta.ethereum.as_mut().and_then(|e| e.consensus.as_mut()) {
            let version = self.beacon.node_version();
            consensus.implementation = xatu_ethereum::client_version::client_from_version(&version);
            consensus.version = version;
        }
        meta
    }

    pub(crate) fn event(&self, name: Name, data: Data, extra: AdditionalData) -> DecoratedEvent {
        self.decorate(name, data, Some(extra))
    }

    pub(crate) fn decorate(&self, name: Name, data: Data, extra: Option<AdditionalData>) -> DecoratedEvent {
        let mut client = self.client_meta();
        client.additional_data = extra;
        DecoratedEvent {
            event: Some(Event {
                name: name as i32,
                date_time: now(),
                id: Uuid::new_v4().to_string(),
            }),
            meta: Some(Meta {
                client: Some(client),
                server: None,
            }),
            data: Some(data),
        }
    }

    pub(crate) fn slots_per_epoch(&self) -> u64 {
        self.beacon.meta().map_or(32, |m| m.slots_per_epoch)
    }

    pub(crate) fn slot_v2(&self, slot: u64) -> Option<SlotV2> {
        Some(SlotV2 {
            number: u64v(slot),
            start_date_time: ts(self.beacon.slot_start(slot)),
        })
    }

    pub(crate) fn epoch_v2(&self, epoch: u64) -> Option<EpochV2> {
        Some(EpochV2 {
            number: u64v(epoch),
            start_date_time: ts(self.beacon.epoch_start(epoch)),
        })
    }

    pub(crate) fn block_identifier(&self, block: &Block) -> BlockIdentifier {
        let slot = block.block.slot().as_u64();
        BlockIdentifier {
            epoch: self.epoch_v2(slot / self.slots_per_epoch()),
            slot: self.slot_v2(slot),
            version: block.block.fork_name_unchecked().to_string(),
            root: root(&block.root),
        }
    }
}

#[cfg(test)]
mod tests {
    use xatu_proto::xatu::{client_meta::AdditionalEthV1BeaconCommitteeData, eth::v1::Committee};

    use super::*;
    use crate::config::{BeaconConfig, BlockArchiveConfig};

    #[test]
    fn events_carry_the_latest_clock_drift() {
        let beacon = BeaconNode::new(
            "test",
            &BeaconConfig {
                address: "http://127.0.0.1:1".into(),
                ..Default::default()
            },
            &BlockArchiveConfig::default(),
            "",
        )
        .unwrap();
        let drift = Arc::new(AtomicI64::new(0));
        let ctx = Ctx::new(beacon, ClientMeta::default(), drift.clone());
        let drift_of = |ctx: &Ctx| {
            ctx.event(
                Name::BeaconApiEthV1BeaconCommittee,
                Data::EthV1BeaconCommittee(Committee::default()),
                AdditionalData::EthV1BeaconCommittee(AdditionalEthV1BeaconCommitteeData::default()),
            )
            .meta
            .and_then(|m| m.client)
            .map(|c| c.clock_drift)
        };
        assert_eq!(drift_of(&ctx), Some(0));

        drift.store(42, Ordering::Relaxed);

        assert_eq!(drift_of(&ctx), Some(42));
    }
}
