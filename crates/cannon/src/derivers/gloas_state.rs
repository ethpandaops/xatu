use anyhow::{Context, Result, anyhow, bail};
use xatu_proto::xatu::DecoratedEvent;

use super::{Deriver, Kind};
use crate::gloas;

impl Deriver {
    pub(super) async fn gloas_state_events(&self, epoch: u64) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        let boundary = epoch * spe;
        let state_id = boundary.to_string();
        let state = ctx
            .beacon
            .gloas_epoch_state(&state_id)
            .await
            .context("failed to fetch beacon state")?;
        if state.slot != boundary {
            bail!(
                "beacon state {state_id} is at slot {}, expected {boundary}",
                state.slot
            );
        }
        let fork_epoch = ctx
            .beacon
            .meta()?
            .fork_epoch("gloas")
            .ok_or_else(|| anyhow!("failed to get gloas fork epoch"))?;
        let input = gloas::StateInput {
            epoch,
            state_id: &state_id,
            state: &state,
            slots_per_epoch: spe,
            fork_epoch,
        };
        Ok(match self.kind {
            Kind::PtcMember => gloas::ptc_members(ctx, &input)?,
            Kind::StateBuilder => gloas::builders(ctx, &input),
            Kind::BuilderPendingPayment => gloas::builder_pending_payments(ctx, &input)?,
            Kind::BuilderPendingWithdrawal => gloas::builder_pending_withdrawals(ctx, &input),
            _ => gloas::payload_availability(ctx, &input)?,
        })
    }
}
