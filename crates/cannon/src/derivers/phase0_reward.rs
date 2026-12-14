use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result, anyhow, bail};
use futures::{StreamExt, TryStreamExt};
use types::SignedBeaconBlock;
use xatu_proto::xatu::{
    self as x,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::E,
    iterator::Position,
    output::Output,
    phase0::{self, EpochRewards},
    util::{i64v, u64v},
};

#[derive(Debug)]
struct EpochError {
    epoch: u64,
    err: anyhow::Error,
}

impl std::fmt::Display for EpochError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "failed to derive epoch {}: {:#}", self.epoch, self.err)
    }
}

impl std::error::Error for EpochError {}
impl Deriver {
    pub(super) fn altair_epoch(&self) -> Result<u64> {
        self.ctx
            .beacon
            .meta()
            .context("failed to obtain spec")?
            .fork_epoch("altair")
            .ok_or_else(|| anyhow!("failed to get the altair fork epoch"))
    }

    pub(super) async fn step_phase0(&self, output: &Output, position: &Position) -> Result<()> {
        self.look_ahead(&position.look_aheads).await;
        if let Err(e) = self.phase0_batch(output, &position.epochs).await {
            let epoch = e.downcast_ref::<EpochError>().map_or(position.next, |x| x.epoch);
            return Err(self.failed_epoch(epoch, e));
        }
        self.iterator
            .update_location(position.last_epoch(), position.direction)
            .await
    }

    async fn phase0_batch(&self, output: &Output, epochs: &[u64]) -> Result<()> {
        let altair = self.altair_epoch()?;
        let (Some(&lo), Some(&hi)) = (epochs.iter().min(), epochs.iter().max()) else {
            bail!("no epochs to derive");
        };
        if hi >= altair {
            bail!("epoch {hi} is not before altair (epoch {altair})");
        }
        let workers = self.cfg.workers.max(1);
        let mut states = HashMap::new();
        let mut missing = Vec::new();
        {
            let cache = self.phase0_states.lock().await;
            for epoch in phase0::states_for(epochs, altair) {
                match cache.get(&epoch) {
                    Some(r) => {
                        states.insert(epoch, Arc::clone(r));
                    }
                    None => missing.push(epoch),
                }
            }
        }
        let loaded: Vec<(u64, Arc<EpochRewards>)> =
            futures::stream::iter(missing)
                .map(|epoch| async move {
                    Ok::<_, anyhow::Error>((epoch, Arc::new(self.load_phase0(epoch).await?)))
                })
                .buffer_unordered(workers)
                .try_collect()
                .await?;
        states.extend(loaded);
        *self.phase0_states.lock().await = [lo.checked_sub(1), Some(lo), Some(hi), hi.checked_add(1)]
            .into_iter()
            .flatten()
            .filter_map(|e| states.get(&e).map(|r| (e, Arc::clone(r))))
            .collect();
        let states = &states;
        futures::stream::iter(epochs.iter().copied())
            .map(|epoch| async move {
                let previous = epoch.checked_sub(1).and_then(|p| states.get(&p));
                let next = if epoch + 1 < altair {
                    states.get(&(epoch + 1))
                } else {
                    None
                };
                self.emit_phase0(output, epoch, previous, states.get(&epoch), next)
                    .await
                    .map_err(|err| anyhow::Error::new(EpochError { epoch, err }))
            })
            .buffer_unordered(workers)
            .try_collect::<Vec<()>>()
            .await?;
        Ok(())
    }

    async fn load_phase0(&self, state_epoch: u64) -> Result<EpochRewards> {
        let slot = (state_epoch + 1) * self.ctx.slots_per_epoch() - 1;
        let load = async {
            let mut state = self.ctx.beacon.phase0_state(&slot.to_string()).await?;
            let spec = Arc::clone(&self.ctx.beacon.meta()?.spec);
            tokio::task::spawn_blocking(xatu_common::logging::in_task_context_blocking(move || {
                phase0::rewards_at(&mut state, slot, &spec)
            }))
            .await?
        };
        load.await
            .map_err(|e| anyhow!("failed to compute rewards from the state at slot {slot}: {e:#}"))
    }

    async fn emit_phase0(
        &self,
        output: &Output,
        epoch: u64,
        previous: Option<&Arc<EpochRewards>>,
        current: Option<&Arc<EpochRewards>>,
        next: Option<&Arc<EpochRewards>>,
    ) -> Result<()> {
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        let current = current.ok_or_else(|| anyhow!("no rewards loaded for epoch {epoch}"))?;
        let mut blocks = Vec::new();
        for slot in epoch * spe..(epoch + 1) * spe {
            let block = ctx
                .beacon
                .get_block(slot, false)
                .await
                .with_context(|| format!("failed to get beacon block for slot {slot}"))?;
            let Some(block) = block else { continue };
            let fork = block.block.fork_name_unchecked();
            if fork != types::ForkName::Base {
                bail!("block at slot {slot} is {fork}, expected phase0");
            }
            blocks.push(block);
        }
        let refs: Vec<&SignedBeaconBlock<E>> = blocks.iter().filter_map(|b| b.block.lighthouse()).collect();
        let rewards = phase0::block_rewards(
            &refs,
            spe,
            previous.map(AsRef::as_ref),
            current,
            next.map(AsRef::as_ref),
        )
        .map_err(|e| anyhow!("failed to compute block rewards for epoch {epoch}: {e:#}"))?;
        let mut events = Vec::with_capacity(rewards.len());
        for (reward, block) in rewards.iter().zip(&blocks) {
            events.push(ctx.event(
                Name::BeaconApiEthV1BeaconPhase0BlockReward,
                D::EthV1BeaconPhase0BlockReward(x::BlockRewardData {
                    proposer_index: u64v(reward.proposer_index),
                    total: u64v(reward.total()),
                    attestations: u64v(reward.attestations),
                    sync_aggregate: None,
                    proposer_slashings: u64v(reward.proposer_slashings),
                    attester_slashings: u64v(reward.attester_slashings),
                }),
                AD::EthV1BeaconPhase0BlockReward(cm::AdditionalEthV1BeaconBlockRewardData {
                    block: Some(ctx.block_identifier(block)),
                }),
            ));
        }
        if let Some(next) = next {
            let extra = cm::AdditionalEthV1BeaconAttestationRewardData {
                state_id: ((epoch + 2) * spe - 1).to_string(),
                epoch: ctx.epoch_v2(epoch),
            };
            for r in &next.attesters {
                events.push(ctx.event(
                    Name::BeaconApiEthV1BeaconPhase0AttestationReward,
                    D::EthV1BeaconPhase0AttestationReward(x::AttestationRewardData {
                        validator_index: u64v(r.validator_index),
                        head: i64v(r.head),
                        target: i64v(r.target),
                        source: i64v(r.source),
                        inclusion_delay: u64v(r.inclusion_delay),
                        inactivity: i64v(r.inactivity),
                    }),
                    AD::EthV1BeaconPhase0AttestationReward(extra.clone()),
                ));
            }
        }
        output
            .send(events)
            .await
            .with_context(|| format!("failed to send events for epoch {epoch}"))
    }
}
