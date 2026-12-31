// The beacon API rewards endpoints only serve Altair onwards, so phase0 rewards are computed from
// beacon states.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Result, anyhow, bail};
use state_processing::{
    common::{
        attesting_indices_base::get_attesting_indices,
        base::{SqrtTotalActiveBalance, get_base_reward},
    },
    per_epoch_processing::base::{
        ValidatorStatuses,
        rewards_and_penalties::{ProposerRewardCalculation, get_attestation_deltas_all},
    },
};
use types::{BeaconState, ChainSpec, SignedBeaconBlock};

use crate::beacon::E;

pub(crate) struct AttesterReward {
    pub(crate) validator_index: u64,
    pub(crate) head: i64,
    pub(crate) target: i64,
    pub(crate) source: i64,
    pub(crate) inclusion_delay: u64,
    pub(crate) inactivity: i64,
}

pub(crate) struct EpochRewards {
    // The transition after this state rewards the attestations of `state_epoch - 1`.
    pub(crate) state_epoch: u64,
    pub(crate) attesters: Vec<AttesterReward>,
    proposer_credits: HashMap<(u64, u64), u64>,
    slashed: HashMap<u64, u64>,
}

fn net(rewards: u64, penalties: u64) -> i64 {
    rewards as i64 - penalties as i64
}

#[derive(Clone, Copy)]
struct Inclusion {
    slot: u64,
    delay: u64,
    proposer: u64,
}

pub(crate) fn epoch_rewards(state: &mut BeaconState<E>, spec: &ChainSpec) -> Result<EpochRewards> {
    let current = state.current_epoch().as_u64();
    let slashed = state
        .validators()
        .iter()
        .enumerate()
        .filter(|(_, v)| v.slashed())
        .map(|(i, v)| {
            (
                i as u64,
                v.effective_balance() / spec.whistleblower_reward_quotient,
            )
        })
        .collect();
    let mut out = EpochRewards {
        state_epoch: current,
        attesters: Vec::new(),
        proposer_credits: HashMap::new(),
        slashed,
    };
    if current == 0 {
        return Ok(out);
    }
    state
        .build_all_committee_caches(spec)
        .map_err(|e| anyhow!("failed to build epochs context: {e:?}"))?;
    let mut statuses =
        ValidatorStatuses::new(state, spec).map_err(|e| anyhow!("failed to compute attester data: {e:?}"))?;
    statuses
        .process_attestations(state)
        .map_err(|e| anyhow!("failed to compute attester data: {e:?}"))?;
    let deltas = get_attestation_deltas_all(state, &statuses, ProposerRewardCalculation::Include, spec)
        .map_err(|e| anyhow!("failed to compute attestation deltas: {e:?}"))?;
    let inclusions = earliest_inclusions(state)?;

    let sqrt_total = SqrtTotalActiveBalance::new(statuses.total_balances.current_epoch());
    let count = statuses.statuses.len();
    let mut attester_inclusion = vec![0u64; count];
    let mut proposer_totals = vec![0u64; count];
    for (i, status) in statuses.statuses.iter().enumerate() {
        if !status.is_eligible || !status.is_previous_epoch_attester || status.is_slashed {
            continue;
        }
        let info = status.inclusion_info;
        let included = inclusions.get(&(i as u64));
        let (Some(info), Some(included)) = (info, included) else {
            bail!("validator {i}: earliest inclusion does not match the attester data");
        };
        if included.proposer != info.proposer_index as u64 || included.delay != info.delay {
            bail!("validator {i}: earliest inclusion does not match the attester data");
        }
        let base = get_base_reward(status.current_epoch_effective_balance, sqrt_total, spec)
            .map_err(|e| anyhow!("failed to compute base reward: {e:?}"))?;
        let proposer_reward = base / spec.proposer_reward_quotient;
        attester_inclusion[i] = (base - proposer_reward)
            .checked_div(info.delay)
            .ok_or_else(|| anyhow!("validator {i}: zero inclusion delay"))?;
        if let Some(total) = proposer_totals.get_mut(info.proposer_index) {
            *total += proposer_reward;
        }
        *out.proposer_credits
            .entry((included.slot, included.proposer))
            .or_default() += proposer_reward;
    }
    for (i, status) in statuses.statuses.iter().enumerate() {
        let delta = &deltas[i];
        let got = attester_inclusion[i] + proposer_totals[i];
        let want = delta.inclusion_delay_delta.rewards;
        if got != want {
            bail!(
                "validator {i}: inclusion split {got} does not add up to the inclusion delay reward {want}"
            );
        }
        if !status.is_eligible {
            continue;
        }
        out.attesters.push(AttesterReward {
            validator_index: i as u64,
            head: net(delta.head_delta.rewards, delta.head_delta.penalties),
            target: net(delta.target_delta.rewards, delta.target_delta.penalties),
            source: net(delta.source_delta.rewards, delta.source_delta.penalties),
            inclusion_delay: attester_inclusion[i],
            inactivity: net(
                delta.inactivity_penalty_delta.rewards,
                delta.inactivity_penalty_delta.penalties,
            ),
        });
    }
    Ok(out)
}

// As in `get_inclusion_delay_deltas`, the first attestation with the smallest inclusion delay counts; its
// slot plus delay is the slot of the block whose proposer earns the proposer reward.
fn earliest_inclusions(state: &BeaconState<E>) -> Result<HashMap<u64, Inclusion>> {
    let base = state
        .as_base()
        .map_err(|e| anyhow!("beacon state is not phase0: {e:?}"))?;
    let mut out: HashMap<u64, Inclusion> = HashMap::new();
    for a in &base.previous_epoch_attestations {
        let committee = state
            .get_beacon_committee(a.data.slot, a.data.index)
            .map_err(|e| anyhow!("{e:?}"))?;
        let participants = get_attesting_indices::<E>(committee.committee, &a.aggregation_bits)
            .map_err(|e| anyhow!("{e:?}"))?;
        for p in participants {
            if out.get(&p).is_some_and(|i| i.delay <= a.inclusion_delay) {
                continue;
            }
            out.insert(
                p,
                Inclusion {
                    slot: a.data.slot.as_u64() + a.inclusion_delay,
                    delay: a.inclusion_delay,
                    proposer: a.proposer_index,
                },
            );
        }
    }
    Ok(out)
}

pub(crate) struct BlockReward {
    pub(crate) proposer_index: u64,
    pub(crate) attestations: u64,
    pub(crate) proposer_slashings: u64,
    pub(crate) attester_slashings: u64,
}

impl BlockReward {
    pub(crate) fn total(&self) -> u64 {
        self.attestations + self.proposer_slashings + self.attester_slashings
    }
}

pub(crate) fn block_rewards(
    blocks: &[&SignedBeaconBlock<E>],
    slots_per_epoch: u64,
    previous: Option<&EpochRewards>,
    end_of_epoch: &EpochRewards,
    next: Option<&EpochRewards>,
) -> Result<Vec<BlockReward>> {
    let epoch = end_of_epoch.state_epoch;
    if previous.is_some_and(|p| p.state_epoch + 1 != epoch)
        || next.is_some_and(|n| n.state_epoch != epoch + 1)
    {
        bail!("rewards around state epoch {epoch} are not for consecutive epochs");
    }
    let in_epoch = |slot: u64| slot / slots_per_epoch == epoch;
    let mut credits: BTreeMap<(u64, u64), u64> = BTreeMap::new();
    for rewards in [Some(end_of_epoch), next].into_iter().flatten() {
        for (inclusion, gwei) in &rewards.proposer_credits {
            if in_epoch(inclusion.0) {
                *credits.entry(*inclusion).or_default() += gwei;
            }
        }
    }
    let mut unclaimed: BTreeMap<u64, u64> = end_of_epoch
        .slashed
        .iter()
        .filter(|(index, _)| !previous.is_some_and(|p| p.slashed.contains_key(index)))
        .map(|(i, r)| (*i, *r))
        .collect();
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let SignedBeaconBlock::Base(b) = block else {
            bail!("block at slot {} is not phase0", block.slot());
        };
        let message = &b.message;
        let slot = message.slot.as_u64();
        if !in_epoch(slot) {
            bail!("block at slot {slot} is outside epoch {epoch}");
        }
        let mut reward = BlockReward {
            proposer_index: message.proposer_index,
            attestations: credits.remove(&(slot, message.proposer_index)).unwrap_or(0),
            proposer_slashings: 0,
            attester_slashings: 0,
        };
        for s in &message.body.proposer_slashings {
            reward.proposer_slashings += unclaimed
                .remove(&s.signed_header_1.message.proposer_index)
                .unwrap_or(0);
        }
        for s in &message.body.attester_slashings {
            let second: BTreeSet<u64> = s.attestation_2.attesting_indices.iter().copied().collect();
            let both: BTreeSet<u64> = s
                .attestation_1
                .attesting_indices
                .iter()
                .copied()
                .filter(|i| second.contains(i))
                .collect();
            for index in both {
                reward.attester_slashings += unclaimed.remove(&index).unwrap_or(0);
            }
        }
        out.push(reward);
    }
    if let Some(((slot, proposer), _)) = credits.first_key_value() {
        bail!(
            "attestations included at slot {slot} by proposer {proposer} earned a reward but no such block was given"
        );
    }
    if let Some((index, _)) = unclaimed.first_key_value() {
        bail!("validator {index} was slashed in epoch {epoch} but no given block slashed it");
    }
    Ok(out)
}

pub(crate) fn states_for(epochs: &[u64], altair: u64) -> Vec<u64> {
    let mut set = BTreeSet::new();
    for &epoch in epochs {
        if epoch > 0 {
            set.insert(epoch - 1);
        }
        set.insert(epoch);
        if epoch + 1 < altair {
            set.insert(epoch + 1);
        }
    }
    set.into_iter().collect()
}

pub(crate) fn rewards_at(state: &mut BeaconState<E>, slot: u64, spec: &ChainSpec) -> Result<EpochRewards> {
    let got = state.slot().as_u64();
    if got != slot {
        bail!("requested the state at slot {slot}, got slot {got}");
    }
    epoch_rewards(state, spec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_cover_neighbouring_phase0_epochs() {
        assert_eq!(states_for(&[0], 4), vec![0, 1]);
        assert_eq!(states_for(&[3, 2], 4), vec![1, 2, 3]);
        assert_eq!(states_for(&[5], 0), vec![4, 5]);
    }
}
