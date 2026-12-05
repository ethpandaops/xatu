use anyhow::{Context, Result};
use types::Epoch;
use xatu_ethereum::beacon::error;
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use crate::{convert::ssz_hex, events::Ctx, util::u64v};

pub(super) async fn proposer_duty_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let spe = ctx.slots_per_epoch();
    let duties = beacon
        .client
        .get_validator_duties_proposer(Epoch::new(epoch))
        .await
        .map_err(error)
        .context("failed to fetch proposer duties")?
        .data;
    Ok(duties
        .into_iter()
        .map(|d| {
            let slot = d.slot.as_u64();
            ctx.event(
                Name::BeaconApiEthV1ProposerDuty,
                D::EthV1ProposerDuty(v1::ProposerDuty {
                    slot: u64v(slot),
                    pubkey: ssz_hex(&d.pubkey),
                    validator_index: u64v(d.validator_index),
                }),
                AD::EthV1ProposerDuty(cm::AdditionalEthV1ProposerDutyData {
                    state_id: "finalized".into(),
                    slot: ctx.slot_v2(slot),
                    epoch: ctx.epoch_v2(slot / spe),
                }),
            )
        })
        .collect())
}
