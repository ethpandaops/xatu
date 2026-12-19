use anyhow::{Context, Result};
use xatu_ethereum::beacon::{error, proposer_duties};
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use crate::{
    events::Ctx,
    util::{hex0x, u64v},
};

pub(super) async fn proposer_duty_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let spe = ctx.slots_per_epoch();
    let duties = proposer_duties(&beacon.client, epoch)
        .await
        .map_err(error)
        .context("failed to fetch proposer duties")?;
    Ok(duties
        .into_iter()
        .map(|d| {
            let slot = d.slot;
            ctx.event(
                Name::BeaconApiEthV1ProposerDuty,
                D::EthV1ProposerDuty(v1::ProposerDuty {
                    slot: u64v(slot),
                    pubkey: hex0x(&d.pubkey),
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
