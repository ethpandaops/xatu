#![expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]

use std::sync::Arc;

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
    pub(crate) client_meta: ClientMeta,
}

impl Ctx {
    pub(crate) fn event(&self, name: Name, data: Data, extra: AdditionalData) -> DecoratedEvent {
        self.decorate(name, data, Some(extra))
    }

    pub(crate) fn decorate(&self, name: Name, data: Data, extra: Option<AdditionalData>) -> DecoratedEvent {
        let mut client = self.client_meta.clone();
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
