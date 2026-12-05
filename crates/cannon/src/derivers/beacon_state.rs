use anyhow::{Context, Result, anyhow};
use eth2::types::StateId;
use types::Slot;
use xatu_ethereum::beacon::error;
use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use crate::{
    convert::{root, ssz_hex},
    events::Ctx,
    util::u64v,
};

fn epoch_state(ctx: &Ctx, epoch: u64) -> (String, StateId) {
    let boundary = epoch * ctx.slots_per_epoch();
    (boundary.to_string(), StateId::Slot(Slot::new(boundary)))
}

pub(super) async fn randao_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let (state_id, state) = epoch_state(ctx, epoch);
    let randao = beacon
        .client
        .get_beacon_states_randao(state, None)
        .await
        .map_err(error)
        .context("failed to fetch randao")?
        .ok_or_else(|| anyhow!("no randao returned"))?
        .data
        .randao;
    Ok(vec![ctx.event(
        Name::BeaconApiEthV1BeaconStateRandao,
        D::EthV1BeaconStateRandao(x::RandaoData {
            randao: root(&randao),
        }),
        AD::EthV1BeaconStateRandao(cm::AdditionalEthV1BeaconStateRandaoData {
            epoch: ctx.epoch_v2(epoch),
            state_id,
        }),
    )])
}

pub(super) async fn finality_checkpoint_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let (state_id, state) = epoch_state(ctx, epoch);
    let f = beacon
        .client
        .get_beacon_states_finality_checkpoints(state)
        .await
        .map_err(error)
        .context("failed to fetch finality checkpoints")?
        .ok_or_else(|| anyhow!("finality checkpoints response is nil"))?
        .data;
    let cp = |c: &types::Checkpoint| {
        Some(v1::Checkpoint {
            epoch: c.epoch.as_u64(),
            root: root(&c.root),
        })
    };
    Ok(vec![ctx.event(
        Name::BeaconApiEthV1BeaconStateFinalityCheckpoint,
        D::EthV1BeaconStateFinalityCheckpoint(x::FinalityCheckpointData {
            previous_justified: cp(&f.previous_justified),
            current_justified: cp(&f.current_justified),
            finalized: cp(&f.finalized),
        }),
        AD::EthV1BeaconStateFinalityCheckpoint(cm::AdditionalEthV1BeaconStateFinalityCheckpointData {
            epoch: ctx.epoch_v2(epoch),
            state_id,
        }),
    )])
}

pub(super) async fn pending_deposit_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let (state_id, state) = epoch_state(ctx, epoch);
    let deposits = beacon
        .client
        .get_beacon_states_pending_deposits(state)
        .await
        .map_err(error)
        .context("failed to fetch pending deposits")?
        .ok_or_else(|| anyhow!("pending deposits response is nil"))?
        .into_data();
    Ok(deposits
        .into_iter()
        .enumerate()
        .map(|(i, d)| {
            ctx.event(
                Name::BeaconApiEthV1BeaconStatePendingDeposit,
                D::EthV1BeaconStatePendingDeposit(x::PendingDepositData {
                    pubkey: ssz_hex(&d.pubkey),
                    withdrawal_credentials: root(&d.withdrawal_credentials),
                    amount: u64v(d.amount),
                    signature: ssz_hex(&d.signature),
                    slot: u64v(d.slot.as_u64()),
                }),
                AD::EthV1BeaconStatePendingDeposit(cm::AdditionalEthV1BeaconStatePendingDepositData {
                    epoch: ctx.epoch_v2(epoch),
                    state_id: state_id.clone(),
                    position_in_queue: u64v(i as u64),
                }),
            )
        })
        .collect())
}

pub(super) async fn pending_partial_withdrawal_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let (state_id, state) = epoch_state(ctx, epoch);
    let items = beacon
        .client
        .get_beacon_states_pending_partial_withdrawals(state)
        .await
        .map_err(error)
        .context("failed to fetch pending partial withdrawals")?
        .ok_or_else(|| anyhow!("pending partial withdrawals response is nil"))?
        .into_data();
    Ok(items
        .into_iter()
        .enumerate()
        .map(|(i, w)| {
            ctx.event(
                Name::BeaconApiEthV1BeaconStatePendingPartialWithdrawal,
                D::EthV1BeaconStatePendingPartialWithdrawal(x::PendingPartialWithdrawalData {
                    validator_index: u64v(w.validator_index),
                    amount: u64v(w.amount),
                    withdrawable_epoch: u64v(w.withdrawable_epoch.as_u64()),
                }),
                AD::EthV1BeaconStatePendingPartialWithdrawal(
                    cm::AdditionalEthV1BeaconStatePendingPartialWithdrawalData {
                        epoch: ctx.epoch_v2(epoch),
                        state_id: state_id.clone(),
                        position_in_queue: u64v(i as u64),
                    },
                ),
            )
        })
        .collect())
}

pub(super) async fn pending_consolidation_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let (state_id, state) = epoch_state(ctx, epoch);
    let items = beacon
        .client
        .get_beacon_states_pending_consolidations(state)
        .await
        .map_err(error)
        .context("failed to fetch pending consolidations")?
        .ok_or_else(|| anyhow!("pending consolidations response is nil"))?
        .into_data();
    Ok(items
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            ctx.event(
                Name::BeaconApiEthV1BeaconStatePendingConsolidation,
                D::EthV1BeaconStatePendingConsolidation(x::PendingConsolidationData {
                    source_index: u64v(c.source_index),
                    target_index: u64v(c.target_index),
                }),
                AD::EthV1BeaconStatePendingConsolidation(
                    cm::AdditionalEthV1BeaconStatePendingConsolidationData {
                        epoch: ctx.epoch_v2(epoch),
                        state_id: state_id.clone(),
                        position_in_queue: u64v(i as u64),
                    },
                ),
            )
        })
        .collect())
}
