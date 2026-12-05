use anyhow::{Context, Result};
use types::SignedExecutionPayloadEnvelope;
use xatu_proto::xatu::{BlockIdentifier, DecoratedEvent};

use super::Deriver;
use crate::{
    beacon::{Block, E},
    events::Ctx,
};

pub(super) type EnvelopeEvents =
    fn(&Ctx, &BlockIdentifier, u64, &SignedExecutionPayloadEnvelope<E>) -> Result<Vec<DecoratedEvent>>;

impl Deriver {
    pub(super) async fn envelope_events(
        &self,
        block: &Block,
        slot: u64,
        events: EnvelopeEvents,
    ) -> Result<Vec<DecoratedEvent>> {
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
        events(ctx, &id, slot, &envelope)
    }
}
