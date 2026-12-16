use anyhow::{Context, Result, anyhow, bail};
use xatu_proto::xatu::DecoratedEvent;

use super::{Deriver, table::StateEvents};
use crate::gloas;

impl Deriver {
    pub(super) async fn gloas_state_events(
        &self,
        epoch: u64,
        events: StateEvents,
        with_previous: bool,
    ) -> Result<Vec<DecoratedEvent>> {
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
        let previous_id = epoch.checked_sub(1).map(|e| (e * spe).to_string());
        let previous = match previous_id.as_deref() {
            Some(id) if with_previous => Some(
                ctx.beacon
                    .gloas_epoch_state(id)
                    .await
                    .context("failed to fetch previous beacon state")?,
            ),
            _ => None,
        };
        let input = gloas::StateInput {
            epoch,
            state_id: &state_id,
            state: &state,
            slots_per_epoch: spe,
            fork_epoch,
            previous: previous_id.as_deref().zip(previous.as_deref()),
        };
        events(ctx, &input)
    }
}
