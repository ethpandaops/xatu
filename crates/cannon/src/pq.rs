use std::collections::HashSet;

use anyhow::{Result, anyhow, bail};
use types::{BeaconState, pubkey_xmss_bytes};
use xatu_ethereum::beacon_block::SignedEnvelope;
use xatu_proto::xatu::{
    self as x, BlockIdentifier, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v2 as ev2,
    event::Name,
};

use crate::{
    beacon::E,
    convert::{address, root},
    events::Ctx,
    gloas::StateInput,
    util::{boolv, hex0x, u64v},
};

pub(crate) struct AttestingSet {
    pub(crate) epoch: u64,
    pub(crate) core: Vec<u64>,
    pub(crate) orbit: Vec<u64>,
    pub(crate) orbit_candidate_count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Preregistration {
    pub(crate) pubkey: String,
    pub(crate) withdrawal_credentials: String,
    pub(crate) vrf_root: String,
    pub(crate) expiry_epoch: u64,
}

pub(crate) struct PqEpochState {
    pub(crate) attesting_sets: Vec<AttestingSet>,
    pub(crate) core_entry_balance: u64,
    pub(crate) effective_balances: Vec<u64>,
    pub(crate) validator_preregistrations: Vec<Preregistration>,
    pub(crate) builder_preregistrations: Vec<Preregistration>,
    pub(crate) validator_keys: Vec<ValidatorKey>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ValidatorKey {
    pub(crate) xmss_pubkey: String,
    pub(crate) vrf_root: String,
    pub(crate) execution_address: String,
    pub(crate) max_effective_balance: u64,
}

impl PqEpochState {
    pub(crate) fn new(state: &BeaconState<E>) -> Option<Self> {
        let BeaconState::Izar(s) = state else {
            return None;
        };
        Some(Self {
            attesting_sets: s
                .attesting_sets
                .iter()
                .map(|set| AttestingSet {
                    epoch: set.epoch.as_u64(),
                    core: set.core().iter().copied().collect(),
                    orbit: set.orbit().iter().copied().collect(),
                    orbit_candidate_count: set.orbit_candidate_count,
                })
                .collect(),
            core_entry_balance: s.core_entry_balance,
            effective_balances: s.validators.iter().map(|v| v.effective_balance).collect(),
            validator_keys: s
                .validators
                .iter()
                .map(|v| ValidatorKey {
                    xmss_pubkey: hex0x(pubkey_xmss_bytes(&v.pubkey).as_bytes()),
                    vrf_root: hex0x(v.vrf_root.as_slice()),
                    execution_address: address(&v.execution_address),
                    max_effective_balance: v.max_effective_balance,
                })
                .collect(),
            validator_preregistrations: Vec::new(),
            builder_preregistrations: Vec::new(),
        })
    }

    fn attesting_set(&self, epoch: u64) -> Option<&AttestingSet> {
        self.attesting_sets.iter().find(|set| set.epoch == epoch)
    }

    pub(crate) fn roles(&self, epoch: u64) -> Option<Roles> {
        self.attesting_set(epoch).map(|set| Roles {
            core: set.core.iter().copied().collect(),
            orbit: set.orbit.iter().copied().collect(),
        })
    }

    fn effective_balance(&self, index: u64) -> Result<u64> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.effective_balances.get(i).copied())
            .ok_or_else(|| anyhow!("attesting set validator {index} is not in the registry"))
    }
}

pub(crate) struct Roles {
    core: HashSet<u64>,
    orbit: HashSet<u64>,
}

impl Roles {
    pub(crate) const CORE: &'static str = "core";
    pub(crate) const ORBIT: &'static str = "orbit";

    pub(crate) fn role(&self, validator: u64) -> Option<&'static str> {
        if self.core.contains(&validator) {
            Some(Self::CORE)
        } else if self.orbit.contains(&validator) {
            Some(Self::ORBIT)
        } else {
            None
        }
    }
}

struct Changes {
    entered: u64,
    left: u64,
}

fn changes(current: &[u64], previous: &[u64]) -> Changes {
    let now: HashSet<u64> = current.iter().copied().collect();
    let before: HashSet<u64> = previous.iter().copied().collect();
    Changes {
        entered: now.difference(&before).count() as u64,
        left: before.difference(&now).count() as u64,
    }
}

pub(crate) fn attesting_set(ctx: &Ctx, input: &StateInput<'_>) -> Result<Vec<DecoratedEvent>> {
    let state = input
        .state
        .pq
        .as_ref()
        .ok_or_else(|| anyhow!("beacon state {} is not a pq state", input.state_id))?;
    let data = attesting_set_data(state, input.epoch)
        .map_err(|e| anyhow!("beacon state {}: {e:#}", input.state_id))?;
    Ok(vec![ctx.event(
        Name::BeaconApiEthV1BeaconStateAttestingSet,
        D::EthV1BeaconStateAttestingSet(data),
        AD::EthV1BeaconStateAttestingSet(cm::AdditionalEthV1BeaconStateAttestingSetData {
            epoch: ctx.epoch_v2(input.epoch),
            state_id: input.state_id.to_string(),
        }),
    )])
}

fn attesting_set_data(state: &PqEpochState, epoch: u64) -> Result<x::AttestingSetData> {
    let Some(current) = state.attesting_set(epoch) else {
        bail!("no attesting set of epoch {epoch}");
    };
    let previous = epoch
        .checked_sub(1)
        .and_then(|previous| state.attesting_set(previous));
    let (previous_core, previous_orbit) =
        previous.map_or((&[][..], &[][..]), |p| (&p.core[..], &p.orbit[..]));
    let core = changes(&current.core, previous_core);
    let orbit = changes(&current.orbit, previous_orbit);
    let core_listed = previous.is_none() || current.core != previous_core;
    let orbit_listed = previous.is_none() || current.orbit != previous_orbit;
    let core_reranked = previous.is_some() && core.entered == 0 && core.left == 0 && core_listed;

    let mut core_effective_balance = 0u64;
    let mut members = Vec::new();
    for (rank, &index) in current.core.iter().enumerate() {
        let effective_balance = state.effective_balance(index)?;
        core_effective_balance = core_effective_balance.saturating_add(effective_balance);
        if core_listed {
            members.push(x::AttestingSetMember {
                validator_index: u64v(index),
                role: Roles::CORE.to_string(),
                core_rank: u64v(rank as u64),
                effective_balance: u64v(effective_balance),
            });
        }
    }
    let mut orbit_effective_balance = 0u64;
    for &index in &current.orbit {
        let effective_balance = state.effective_balance(index)?;
        orbit_effective_balance = orbit_effective_balance.saturating_add(effective_balance);
        if orbit_listed {
            members.push(x::AttestingSetMember {
                validator_index: u64v(index),
                role: Roles::ORBIT.to_string(),
                core_rank: None,
                effective_balance: u64v(effective_balance),
            });
        }
    }

    Ok(x::AttestingSetData {
        core_size: u64v(current.core.len() as u64),
        orbit_size: u64v(current.orbit.len() as u64),
        orbit_candidate_count: u64v(current.orbit_candidate_count),
        core_entry_balance: u64v(state.core_entry_balance),
        core_effective_balance: u64v(core_effective_balance),
        orbit_effective_balance: u64v(orbit_effective_balance),
        core_entered: u64v(core.entered),
        core_left: u64v(core.left),
        orbit_entered: u64v(orbit.entered),
        orbit_left: u64v(orbit.left),
        core_reranked: boolv(core_reranked),
        has_previous: boolv(previous.is_some()),
        core_listed: boolv(core_listed),
        orbit_listed: boolv(orbit_listed),
        members,
    })
}

fn pq_execution_request_events<T>(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
    requests: impl FnOnce(ev2::ExecutionRequestsPq) -> Vec<T>,
    event: impl Fn(T, cm::AdditionalEthV2BeaconBlockPqExecutionRequestData) -> (Name, D, AD),
) -> Vec<DecoratedEvent> {
    let Some(all) = envelope.pq_execution_requests() else {
        return Vec::new();
    };
    let payload = envelope.payload();
    let block_hash = root(&payload.block_hash.into_root());
    requests(all)
        .into_iter()
        .enumerate()
        .map(|(position, request)| {
            let (name, data, extra) = event(
                request,
                cm::AdditionalEthV2BeaconBlockPqExecutionRequestData {
                    block: Some(id.clone()),
                    position_in_block: u64v(position as u64),
                    block_number: u64v(payload.block_number),
                    block_hash: block_hash.clone(),
                },
            );
            ctx.event(name, data, extra)
        })
        .collect()
}

pub(crate) fn voluntary_exit_requests(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    pq_execution_request_events(
        ctx,
        id,
        envelope,
        |r| r.voluntary_exits,
        |request, extra| {
            (
                Name::BeaconApiEthV2BeaconBlockExecutionRequestVoluntaryExit,
                D::EthV2BeaconBlockExecutionRequestVoluntaryExit(request),
                AD::EthV2BeaconBlockExecutionRequestVoluntaryExit(extra),
            )
        },
    )
}

pub(crate) fn validator_preregistration_requests(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    pq_execution_request_events(
        ctx,
        id,
        envelope,
        |r| r.validator_preregistrations,
        |request, extra| {
            (
                Name::BeaconApiEthV2BeaconBlockExecutionRequestValidatorPreregistration,
                D::EthV2BeaconBlockExecutionRequestValidatorPreregistration(request),
                AD::EthV2BeaconBlockExecutionRequestValidatorPreregistration(extra),
            )
        },
    )
}

pub(crate) fn builder_preregistration_requests(
    ctx: &Ctx,
    id: &BlockIdentifier,
    envelope: &SignedEnvelope<E>,
) -> Vec<DecoratedEvent> {
    pq_execution_request_events(
        ctx,
        id,
        envelope,
        |r| r.builder_preregistrations,
        |request, extra| {
            (
                Name::BeaconApiEthV2BeaconBlockExecutionRequestBuilderPreregistration,
                D::EthV2BeaconBlockExecutionRequestBuilderPreregistration(request),
                AD::EthV2BeaconBlockExecutionRequestBuilderPreregistration(extra),
            )
        },
    )
}

fn changed_validator_keys<'a>(
    current: &'a [ValidatorKey],
    previous: &[ValidatorKey],
) -> impl Iterator<Item = (usize, &'a ValidatorKey)> {
    current
        .iter()
        .enumerate()
        .filter(move |(index, key)| previous.get(*index) != Some(*key))
}

pub(crate) fn validator_pq_keys(ctx: &Ctx, input: &StateInput<'_>) -> Result<Vec<DecoratedEvent>> {
    let state = input
        .state
        .pq
        .as_ref()
        .ok_or_else(|| anyhow!("beacon state {} is not a pq state", input.state_id))?;
    let previous = input
        .previous
        .and_then(|(_, previous)| previous.pq.as_ref())
        .map_or(&[][..], |p| &p.validator_keys[..]);
    let validators: Vec<x::ValidatorPqKey> = changed_validator_keys(&state.validator_keys, previous)
        .map(|(index, key)| x::ValidatorPqKey {
            index: u64v(index as u64),
            xmss_pubkey: key.xmss_pubkey.clone(),
            vrf_root: key.vrf_root.clone(),
            execution_address: key.execution_address.clone(),
            max_effective_balance: u64v(key.max_effective_balance),
        })
        .collect();
    if validators.is_empty() {
        return Ok(Vec::new());
    }
    Ok(vec![ctx.event(
        Name::BeaconApiEthV1BeaconStateValidatorPqKey,
        D::EthV1BeaconStateValidatorPqKey(x::ValidatorPqKeysData { validators }),
        AD::EthV1BeaconStateValidatorPqKey(cm::AdditionalEthV1BeaconStateValidatorPqKeysData {
            epoch: ctx.epoch_v2(input.epoch),
            state_id: input.state_id.to_string(),
        }),
    )])
}

#[derive(Debug, PartialEq, Eq)]
struct PreregistrationChange<'a> {
    kind: &'static str,
    change: &'static str,
    position: usize,
    preregistration: &'a Preregistration,
}

fn preregistration_changes<'a>(
    kind: &'static str,
    epoch: u64,
    current: &'a [Preregistration],
    previous: &'a [Preregistration],
) -> Vec<PreregistrationChange<'a>> {
    let now: HashSet<&Preregistration> = current.iter().collect();
    let before: HashSet<&Preregistration> = previous.iter().collect();
    let removed = previous
        .iter()
        .enumerate()
        .filter(|(_, p)| !now.contains(p))
        .map(|(position, p)| PreregistrationChange {
            kind,
            change: if p.expiry_epoch <= epoch {
                "expired"
            } else {
                "consumed"
            },
            position,
            preregistration: p,
        });
    let added = current
        .iter()
        .enumerate()
        .filter(|(_, p)| !before.contains(p))
        .map(|(position, p)| PreregistrationChange {
            kind,
            change: "added",
            position,
            preregistration: p,
        });
    removed.chain(added).collect()
}

pub(crate) fn preregistrations(ctx: &Ctx, input: &StateInput<'_>) -> Result<Vec<DecoratedEvent>> {
    let state = input
        .state
        .pq
        .as_ref()
        .ok_or_else(|| anyhow!("beacon state {} is not a pq state", input.state_id))?;
    let (previous_id, previous) = match input.previous {
        Some((id, previous)) => (id, previous.pq.as_ref()),
        None => ("", None),
    };
    let none = Vec::new();
    let (previous_validators, previous_builders) = previous.map_or((&none, &none), |p| {
        (&p.validator_preregistrations, &p.builder_preregistrations)
    });
    let epoch = input.epoch;
    let changes = preregistration_changes(
        "validator",
        epoch,
        &state.validator_preregistrations,
        previous_validators,
    )
    .into_iter()
    .chain(preregistration_changes(
        "builder",
        epoch,
        &state.builder_preregistrations,
        previous_builders,
    ));
    Ok(changes
        .map(|c| {
            ctx.event(
                Name::BeaconApiEthV1BeaconStatePreregistration,
                D::EthV1BeaconStatePreregistration(x::PreregistrationData {
                    kind: c.kind.to_string(),
                    change: c.change.to_string(),
                    pubkey: c.preregistration.pubkey.clone(),
                    withdrawal_credentials: c.preregistration.withdrawal_credentials.clone(),
                    vrf_root: c.preregistration.vrf_root.clone(),
                    expiry_epoch: u64v(c.preregistration.expiry_epoch),
                    position: u64v(c.position as u64),
                }),
                AD::EthV1BeaconStatePreregistration(cm::AdditionalEthV1BeaconStatePreregistrationData {
                    epoch: ctx.epoch_v2(epoch),
                    state_id: input.state_id.to_string(),
                    previous_state_id: previous_id.to_string(),
                }),
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use ssz::Encode;
    use types::{ChainSpec, ForkName};

    use super::*;
    use crate::gloas::GloasEpochState;

    const GWEI: u64 = 1_000_000_000;

    #[test]
    fn izar_states_decode_reencode_and_hash_like_the_spec() {
        let bytes = snap::raw::Decoder::new()
            .decompress_vec(include_bytes!(
                "../../ethereum/tests/fixtures/izar/beacon_state.ssz_snappy"
            ))
            .unwrap();
        let roots: serde_json::Value = serde_json::from_str(include_str!(
            "../../ethereum/tests/fixtures/izar/beacon_state.roots.json"
        ))
        .unwrap();
        let spec = ForkName::Izar.make_genesis_spec(ChainSpec::mainnet());

        let mut state = BeaconState::<E>::from_ssz_bytes(&bytes, &spec).unwrap();

        assert_eq!(state.as_ssz_bytes(), bytes);
        assert_eq!(root(&state.canonical_root().unwrap()), roots["state"]);

        let pq = GloasEpochState::new(&state).unwrap().pq.unwrap();
        let set = pq.attesting_set(101).unwrap();
        assert_eq!(
            (&set.core[..], &set.orbit[..], set.orbit_candidate_count),
            (&[3, 2][..], &[0][..], 3)
        );
        assert_eq!(pq.core_entry_balance, 1_260_698_020_076_452_858);
        assert_eq!(pq.effective_balances[1], 3_114_819_031_907_431_849);
        assert_eq!(
            pq.validator_keys[1],
            ValidatorKey {
                xmss_pubkey:
                    "0xe9f7ba2de1b2ddda5b44274310d152b717d33f221f1e48ff3d5ed55cf363041e8d64b5cd2a8f95a0"
                        .to_string(),
                vrf_root:
                    "0xaf1b1df5f6e1c2035e3c3e592a55fc80653e71655aed29ed4fe58d4666086166757f311111507693"
                        .to_string(),
                execution_address: address(&"0x18aec82e052605ec708ba87f06c45ae36323a5ec".parse().unwrap()),
                max_effective_balance: 1_464_450_120_889_118_678,
            }
        );
    }

    fn set(epoch: u64, core: &[u64], orbit: &[u64]) -> AttestingSet {
        AttestingSet {
            epoch,
            core: core.to_vec(),
            orbit: orbit.to_vec(),
            orbit_candidate_count: 9,
        }
    }

    fn state(sets: Vec<AttestingSet>) -> PqEpochState {
        PqEpochState {
            attesting_sets: sets,
            core_entry_balance: 7 * GWEI,
            effective_balances: (0..10).map(|i| (32 + i) * GWEI).collect(),
            validator_preregistrations: Vec::new(),
            builder_preregistrations: Vec::new(),
            validator_keys: Vec::new(),
        }
    }

    fn listed(data: &x::AttestingSetData) -> Vec<(u64, &str, Option<u64>, u64)> {
        data.members
            .iter()
            .map(|m| {
                (
                    m.validator_index.unwrap().value,
                    m.role.as_str(),
                    m.core_rank.map(|r| r.value),
                    m.effective_balance.unwrap().value / GWEI,
                )
            })
            .collect()
    }

    fn counts(data: &x::AttestingSetData) -> [u64; 4] {
        [
            data.core_entered.unwrap().value,
            data.core_left.unwrap().value,
            data.orbit_entered.unwrap().value,
            data.orbit_left.unwrap().value,
        ]
    }

    #[test]
    fn a_reranked_core_is_listed_in_its_new_rank_order_and_an_unchanged_orbit_is_not() {
        let state = state(vec![
            set(4, &[3, 1, 5], &[0, 8]),
            set(5, &[5, 3, 1], &[0, 8]),
            set(6, &[5, 3, 1], &[2, 7]),
        ]);

        let data = attesting_set_data(&state, 5).unwrap();

        assert_eq!(
            listed(&data),
            [
                (5, "core", Some(0), 37),
                (3, "core", Some(1), 35),
                (1, "core", Some(2), 33)
            ]
        );
        assert_eq!(counts(&data), [0, 0, 0, 0]);
        assert!(data.core_reranked.unwrap().value);
        assert!(data.core_listed.unwrap().value);
        assert!(!data.orbit_listed.unwrap().value);
        assert_eq!(data.core_effective_balance.unwrap().value, (37 + 35 + 33) * GWEI);
        assert_eq!(data.orbit_effective_balance.unwrap().value, (32 + 40) * GWEI);
        assert_eq!(data.core_entry_balance.unwrap().value, 7 * GWEI);
        assert_eq!(data.orbit_candidate_count.unwrap().value, 9);
    }

    #[test]
    fn membership_changes_count_entries_and_exits_against_the_previous_epoch() {
        let state = state(vec![set(9, &[3, 1, 5], &[0, 8]), set(10, &[3, 6, 1], &[2, 8])]);

        let data = attesting_set_data(&state, 10).unwrap();

        assert_eq!(counts(&data), [1, 1, 1, 1]);
        assert!(!data.core_reranked.unwrap().value);
        assert_eq!(
            listed(&data),
            [
                (3, "core", Some(0), 35),
                (6, "core", Some(1), 38),
                (1, "core", Some(2), 33),
                (2, "orbit", None, 34),
                (8, "orbit", None, 40),
            ]
        );
    }

    #[test]
    fn without_the_previous_set_the_whole_set_is_listed_and_counted_as_entered() {
        let state = state(vec![set(0, &[3, 1], &[0]), set(1, &[3, 1], &[2])]);

        let data = attesting_set_data(&state, 0).unwrap();

        assert!(!data.has_previous.unwrap().value);
        assert_eq!(counts(&data), [2, 0, 1, 0]);
        assert_eq!(listed(&data).len(), 3);

        let unchanged = attesting_set_data(&state, 1).unwrap();
        assert!(unchanged.has_previous.unwrap().value);
        assert_eq!(listed(&unchanged), [(2, "orbit", None, 34)]);
    }

    #[test]
    fn an_epoch_whose_set_the_state_does_not_hold_or_a_member_outside_the_registry_fails() {
        assert!(attesting_set_data(&state(vec![set(3, &[1], &[])]), 4).is_err());
        assert!(attesting_set_data(&state(vec![set(3, &[11], &[])]), 3).is_err());
    }

    fn prereg(key: u8, expiry_epoch: u64) -> Preregistration {
        Preregistration {
            pubkey: format!("0x{}", format!("{key:02x}").repeat(40)),
            withdrawal_credentials: format!("0x{}", "01".repeat(32)),
            vrf_root: format!("0x{}", "02".repeat(40)),
            expiry_epoch,
        }
    }

    #[test]
    fn preregistrations_removed_before_their_expiry_were_consumed_and_after_it_expired() {
        let previous = [prereg(1, 9), prereg(2, 30), prereg(3, 40)];
        let current = [prereg(3, 40), prereg(4, 50)];

        let changes: Vec<_> = preregistration_changes("validator", 10, &current, &previous)
            .into_iter()
            .map(|c| (c.change, c.position, c.preregistration.expiry_epoch))
            .collect();

        assert_eq!(
            changes,
            [("expired", 0, 9), ("consumed", 1, 30), ("added", 1, 50)]
        );
        assert_eq!(
            preregistration_changes("builder", 10, &current, &current).len(),
            0
        );
    }

    #[test]
    fn validator_keys_are_listed_when_new_or_changed() {
        let key = |k: u8, v: u8| ValidatorKey {
            xmss_pubkey: format!("0x{}", format!("{k:02x}").repeat(40)),
            vrf_root: format!("0x{}", format!("{v:02x}").repeat(40)),
            execution_address: format!("0x{}", "11".repeat(20)),
            max_effective_balance: 2048 * GWEI,
        };
        let previous = [key(1, 1), key(2, 2), key(3, 3)];
        let current = [key(1, 1), key(2, 9), key(3, 3), key(4, 4)];

        let changed: Vec<usize> = changed_validator_keys(&current, &previous)
            .map(|(i, _)| i)
            .collect();

        assert_eq!(changed, [1, 3]);
        assert_eq!(changed_validator_keys(&current, &[]).count(), 4);
    }
}
