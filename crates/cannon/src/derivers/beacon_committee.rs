use anyhow::{Context, Result, anyhow, bail};
use eth2::types::StateId;
use types::Slot;
use xatu_ethereum::beacon::error;
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use crate::{events::Ctx, util::u64v};

pub(super) async fn beacon_committee_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let spe = ctx.slots_per_epoch();
    let boundary = epoch * spe;
    let state = StateId::Slot(Slot::new(boundary));
    let committees = beacon
        .client
        .get_beacon_states_committees(state, None, None, None)
        .await
        .map_err(error)
        .context("failed to fetch beacon committees")?
        .ok_or_else(|| anyhow!("failed to fetch beacon committees: not found"))?
        .data;
    let (min, max) = (boundary, boundary + spe - 1);
    let mut events = Vec::with_capacity(committees.len());
    for c in committees {
        let slot = c.slot.as_u64();
        if slot < min || slot > max {
            bail!(
                "beacon committee slot outside of epoch. (epoch: {epoch}, slot: {slot}, min: {min}, max: {max})"
            );
        }
        events.push(ctx.event(
            Name::BeaconApiEthV1BeaconCommittee,
            D::EthV1BeaconCommittee(v1::Committee {
                slot: u64v(slot),
                index: u64v(c.index),
                validators: c.validators.into_iter().filter_map(u64v).collect(),
            }),
            AD::EthV1BeaconCommittee(cm::AdditionalEthV1BeaconCommitteeData {
                state_id: "finalized".into(),
                slot: ctx.slot_v2(slot),
                epoch: ctx.epoch_v2(slot / spe),
            }),
        ));
    }
    Ok(events)
}
