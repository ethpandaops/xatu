use anyhow::{Context, Result, anyhow};
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use super::payload_parts;
use crate::{
    beacon::Block,
    convert::{gloas_withdrawals, withdrawals},
    events::Ctx,
};

pub(super) async fn withdrawal_events(ctx: &Ctx, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
    let b = &block.block;
    let id = || ctx.block_identifier(block);
    let ws = if b.fork_name_unchecked().gloas_enabled() {
        ctx.beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .with_context(|| format!("failed to fetch execution payload envelope for slot {slot}"))
            .context("failed to get withdrawals")?
            .map_or_else(Vec::new, |e| gloas_withdrawals(&e.message.payload.withdrawals))
    } else {
        withdrawals(
            payload_parts(b)
                .and_then(|p| p.withdrawals)
                .ok_or_else(|| anyhow!("failed to obtain withdrawals"))
                .context("failed to get withdrawals")?,
        )
    };
    Ok(ws
        .into_iter()
        .map(|w| {
            ctx.event(
                Name::BeaconApiEthV2BeaconBlockWithdrawal,
                D::EthV2BeaconBlockWithdrawal(w),
                AD::EthV2BeaconBlockWithdrawal(cm::AdditionalEthV2BeaconBlockWithdrawalData {
                    block: Some(id()),
                }),
            )
        })
        .collect())
}
