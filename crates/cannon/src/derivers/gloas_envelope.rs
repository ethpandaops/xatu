use anyhow::{Context, Result};
use xatu_proto::xatu::DecoratedEvent;

use super::{Deriver, Kind};
use crate::{beacon::Block, gloas};

impl Deriver {
    pub(super) async fn envelope_events(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        if !block.block.fork_name_unchecked().gloas_enabled() {
            return Ok(Vec::new());
        }
        let ctx = &*self.ctx;
        let id = ctx.block_identifier(block);
        let Some(envelope) = ctx
            .beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .with_context(|| format!("failed to get execution payload envelope for slot {slot}"))?
        else {
            return Ok(Vec::new());
        };
        Ok(match self.kind {
            Kind::BuilderDeposit => gloas::builder_deposits(ctx, &id, &envelope),
            Kind::BuilderExit => gloas::builder_exits(ctx, &id, &envelope),
            Kind::BlockAccessListSummary => gloas::access_list_summary(ctx, &id, slot, &envelope)?,
            _ => gloas::access_list(ctx, &id, &envelope),
        })
    }
}
