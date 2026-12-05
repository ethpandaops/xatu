use anyhow::{Context, Result};
use xatu_proto::xatu::DecoratedEvent;

use super::{Deriver, table::SlotEvents};
use crate::{iterator::Position, output::Output};

impl Deriver {
    pub(super) async fn step_block_access_list(
        &self,
        output: &Output,
        position: &Position,
        events: SlotEvents,
    ) -> Result<()> {
        self.look_ahead(&position.look_aheads).await;
        let epoch = position.next;
        self.stream_access_list(output, epoch, events)
            .await
            .map_err(|e| self.failed_epoch(epoch, e))?;
        self.iterator
            .update_location(position.next, position.direction)
            .await?;
        *self.bal_resume.lock().await = None;
        Ok(())
    }

    async fn stream_access_list(&self, output: &Output, epoch: u64, events: SlotEvents) -> Result<()> {
        let spe = self.ctx.slots_per_epoch();
        let (first, end) = (epoch * spe, (epoch + 1) * spe);
        let max = self.cfg.max_rows_per_batch.max(1);
        let start = match *self.bal_resume.lock().await {
            Some((e, slot)) if e == epoch && slot > first => slot.min(end),
            _ => first,
        };
        let mut pending = Vec::new();
        for slot in start..end {
            let events = self
                .process_slot(slot, events)
                .await
                .with_context(|| format!("failed to process slot {slot}"))?;
            if !pending.is_empty() && pending.len() + events.len() > max {
                self.flush_access_list(output, &mut pending, epoch, slot).await?;
            }
            pending.extend(events);
            if pending.len() >= max {
                self.flush_access_list(output, &mut pending, epoch, slot + 1)
                    .await?;
            }
        }
        self.flush_access_list(output, &mut pending, epoch, end).await
    }

    async fn flush_access_list(
        &self,
        output: &Output,
        pending: &mut Vec<DecoratedEvent>,
        epoch: u64,
        through: u64,
    ) -> Result<()> {
        let max = self.cfg.max_rows_per_batch.max(1);
        let mut events = std::mem::take(pending);
        while !events.is_empty() {
            let rest = events.split_off(max.min(events.len()));
            tracing::debug!(rows = events.len(), "Sending BAL batch");
            output.send(events).await.context("failed to send events")?;
            events = rest;
        }
        *self.bal_resume.lock().await = Some((epoch, through));
        Ok(())
    }
}
