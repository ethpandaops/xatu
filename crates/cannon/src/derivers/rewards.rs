use std::collections::HashMap;

use anyhow::{Context, Result};
use eth2::types::{BlockId, ValidatorId};
use types::{Epoch, Slot};
use xatu_ethereum::beacon::error;
use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::Block,
    events::Ctx,
    util::{i64v, u64v},
};

impl Deriver {
    pub(super) async fn block_reward(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let r = ctx
            .beacon
            .client
            .get_beacon_rewards_blocks(BlockId::Slot(Slot::new(slot)))
            .await
            .map_err(error)
            .with_context(|| format!("failed to get block rewards for slot {slot}"))?
            .data;
        Ok(vec![ctx.event(
            Name::BeaconApiEthV1BeaconBlockReward,
            D::EthV1BeaconBlockReward(x::BlockRewardData {
                proposer_index: u64v(r.proposer_index),
                total: u64v(r.total),
                attestations: u64v(r.attestations),
                sync_aggregate: u64v(r.sync_aggregate),
                proposer_slashings: u64v(r.proposer_slashings),
                attester_slashings: u64v(r.attester_slashings),
            }),
            AD::EthV1BeaconBlockReward(cm::AdditionalEthV1BeaconBlockRewardData {
                block: Some(ctx.block_identifier(block)),
            }),
        )])
    }

    pub(super) async fn sync_committee_rewards(&self, block: &Block) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let fork = block.block.fork_name_unchecked();
        if !fork.altair_enabled() || fork.izar_enabled() {
            return Ok(Vec::new());
        }
        let id = ctx.block_identifier(block);
        let rewards = ctx
            .beacon
            .client
            .post_beacon_rewards_sync_committee(BlockId::Root(block.root), &[])
            .await
            .map_err(error)
            .context("failed to get sync committee rewards from beacon node")?
            .data;
        let mut summed: Vec<(u64, i64)> = Vec::with_capacity(rewards.len());
        let mut positions: HashMap<u64, usize> = HashMap::with_capacity(rewards.len());
        for r in rewards {
            if let Some(&i) = positions.get(&r.validator_index) {
                summed[i].1 += r.reward;
            } else {
                positions.insert(r.validator_index, summed.len());
                summed.push((r.validator_index, r.reward));
            }
        }
        Ok(summed
            .into_iter()
            .map(|(validator, reward)| {
                ctx.event(
                    Name::BeaconApiEthV1BeaconSyncCommitteeReward,
                    D::EthV1BeaconSyncCommitteeReward(x::SyncCommitteeRewardData {
                        validator_index: u64v(validator),
                        reward: i64v(reward),
                    }),
                    AD::EthV1BeaconSyncCommitteeReward(cm::AdditionalEthV1BeaconSyncCommitteeRewardData {
                        block: Some(id.clone()),
                    }),
                )
            })
            .collect())
    }
}

pub(super) async fn attestation_reward_events(ctx: &Ctx, epoch: u64) -> Result<Vec<DecoratedEvent>> {
    let beacon = &ctx.beacon;
    let rewards = beacon
        .client
        .post_beacon_rewards_attestations(Epoch::new(epoch), &Vec::<ValidatorId>::new())
        .await
        .map_err(error)
        .context("failed to fetch attestation rewards")?
        .data;
    let extra = cm::AdditionalEthV1BeaconAttestationRewardData {
        state_id: "finalized".into(),
        epoch: ctx.epoch_v2(epoch),
    };
    Ok(rewards
        .total_rewards
        .into_iter()
        .map(|r| {
            ctx.event(
                Name::BeaconApiEthV1BeaconAttestationReward,
                D::EthV1BeaconAttestationReward(x::AttestationRewardData {
                    validator_index: u64v(r.validator_index),
                    head: i64v(r.head),
                    target: i64v(r.target),
                    source: i64v(r.source),
                    inclusion_delay: r.inclusion_delay.and_then(|d| u64v(d.value)),
                    inactivity: i64v(r.inactivity),
                }),
                AD::EthV1BeaconAttestationReward(extra.clone()),
            )
        })
        .collect())
}
