use std::collections::{HashMap, hash_map::Entry};

use anyhow::{Context, Result, anyhow, bail};
use types::AttestationRef;
use xatu_ethereum::beacon_block::bls_signature;
use xatu_proto::xatu::{
    self as x, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::{Block, E},
    convert::{root, ssz_hex},
    pq::Roles,
    util::{boolv, u64v},
};

struct CommitteeAttesters {
    index: u64,
    validators: Vec<u64>,
}

#[derive(Default)]
struct DelaySummary {
    count: u64,
    min: Option<u64>,
    max: u64,
    sum: u64,
}

impl DelaySummary {
    fn add(&mut self, delay: u64) {
        self.count += 1;
        self.min = Some(self.min.map_or(delay, |m| m.min(delay)));
        self.max = self.max.max(delay);
        self.sum += delay;
    }
}

impl Deriver {
    async fn committee_attesters(
        &self,
        attestation: AttestationRef<'_, E>,
    ) -> Result<Vec<CommitteeAttesters>> {
        let beacon = &self.ctx.beacon;
        let data = attestation.data();
        let slot = data.slot.as_u64();
        let epoch = slot / self.ctx.slots_per_epoch();
        let (aggregation_bits, committee_bits): (Vec<bool>, Vec<bool>) = match attestation {
            AttestationRef::Base(a) => {
                let committees = beacon
                    .fetch_beacon_committee(epoch)
                    .await
                    .with_context(|| format!("error fetching beacon committee for epoch {epoch}"))
                    .context("failed to get attestating validator indexes")?;
                let committee = committees
                    .iter()
                    .find(|c| c.slot.as_u64() == slot && c.index == data.index)
                    .ok_or_else(|| anyhow!("validator index not found"))
                    .context("failed to get attestating validator indexes")?;
                let mut validators = Vec::new();
                for pos in 0..a.aggregation_bits.len() {
                    if a.aggregation_bits.get(pos).unwrap_or(false) {
                        let v = committee.validators.get(pos).copied().ok_or_else(|| {
                            anyhow!(
                                "failed to get validator index for position {pos}: position {pos} is out of range for slot {slot} in epoch {epoch} in committee {}",
                                data.index
                            )
                        }).context("failed to get attestating validator indexes")?;
                        validators.push(v);
                    }
                }
                return Ok(vec![CommitteeAttesters {
                    index: data.index,
                    validators,
                }]);
            }
            AttestationRef::Electra(a) => (
                a.aggregation_bits.iter().collect(),
                a.committee_bits.iter().collect(),
            ),
            AttestationRef::Gloas(a) => (
                a.aggregation_bits.iter().collect(),
                a.committee_bits.iter().collect(),
            ),
            AttestationRef::Izar(a) => (
                a.aggregation_bits.iter().collect(),
                a.committee_bits.iter().collect(),
            ),
        };
        let committees = beacon
            .fetch_beacon_committee(epoch)
            .await
            .context("failed to get committees for epoch")?;
        let mut offset = 0usize;
        let mut attesters = Vec::new();
        for (committee_index, set) in committee_bits.into_iter().enumerate() {
            if !set {
                continue;
            }
            let committee = committees
                .iter()
                .find(|c| c.slot.as_u64() == slot && c.index == committee_index as u64)
                .ok_or_else(|| anyhow!("committee {committee_index} in slot {slot} not found"))?;
            let validators = committee
                .validators
                .iter()
                .enumerate()
                .filter(|(i, _)| aggregation_bits.get(offset + i).copied().unwrap_or(false))
                .map(|(_, v)| *v)
                .collect();
            attesters.push(CommitteeAttesters {
                index: committee_index as u64,
                validators,
            });
            offset += committee.validators.len();
        }
        Ok(attesters)
    }

    async fn attesting_roles<'a>(
        &self,
        cache: &'a mut HashMap<u64, Roles>,
        block: &Block,
        epoch: u64,
    ) -> Result<&'a Roles> {
        if let Entry::Vacant(entry) = cache.entry(epoch) {
            let spe = self.ctx.slots_per_epoch();
            let state_id = (block.block.slot().as_u64() / spe * spe).to_string();
            let state = self
                .ctx
                .beacon
                .gloas_epoch_state(&state_id)
                .await
                .with_context(|| format!("failed to fetch the attesting set of epoch {epoch}"))?;
            let roles =
                state.pq.as_ref().and_then(|pq| pq.roles(epoch)).ok_or_else(|| {
                    anyhow!("beacon state {state_id} holds no attesting set of epoch {epoch}")
                })?;
            entry.insert(roles);
        }
        cache
            .get(&epoch)
            .ok_or_else(|| anyhow!("attesting set of epoch {epoch} is not cached"))
    }

    fn validator_roles(roles: &Roles, epoch: u64, validators: &[u64]) -> Result<Vec<String>> {
        validators
            .iter()
            .map(|&v| {
                roles.role(v).map(str::to_string).ok_or_else(|| {
                    anyhow!("validator {v} attested at epoch {epoch} outside its attesting set")
                })
            })
            .collect()
    }

    pub(super) async fn elaborated_attestations(&self, block: &Block) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        let id = ctx.block_identifier(block);
        let mut events = Vec::new();
        let mut roles = HashMap::new();
        let attestations: Vec<AttestationRef<'_, E>> = block.block.attestations();
        for (position, attestation) in attestations.into_iter().enumerate() {
            let data = attestation.data();
            let slot = data.slot.as_u64();
            let epoch = slot / spe;
            let target = data.target.epoch.as_u64();
            let signature = bls_signature(&attestation.signature());
            let (payload_present, committee_bits, signature_count) = match attestation {
                AttestationRef::Base(_) => (None, String::new(), None),
                AttestationRef::Electra(a) => (None, ssz_hex(&a.committee_bits), None),
                AttestationRef::Gloas(a) => (Some(data.index == 1), ssz_hex(&a.committee_bits), None),
                AttestationRef::Izar(a) => (
                    Some(data.index == 1),
                    ssz_hex(&a.committee_bits),
                    Some(a.signature.len() as u64),
                ),
            };
            for committee in self.committee_attesters(attestation).await? {
                let validator_roles = if matches!(attestation, AttestationRef::Izar(_)) {
                    let roles = self.attesting_roles(&mut roles, block, target).await?;
                    Self::validator_roles(roles, target, &committee.validators)?
                } else {
                    Vec::new()
                };
                let index = match attestation {
                    AttestationRef::Base(_) => data.index,
                    _ => committee.index,
                };
                let att = v1::ElaboratedAttestation {
                    signature: signature.clone(),
                    data: Some(v1::AttestationDataV2 {
                        slot: u64v(slot),
                        index: u64v(index),
                        beacon_block_root: root(&data.beacon_block_root),
                        source: Some(v1::CheckpointV2 {
                            epoch: u64v(data.source.epoch.as_u64()),
                            root: root(&data.source.root),
                        }),
                        target: Some(v1::CheckpointV2 {
                            epoch: u64v(target),
                            root: root(&data.target.root),
                        }),
                        original_data_index: None,
                    }),
                    validator_indexes: committee.validators.into_iter().filter_map(u64v).collect(),
                    payload_present: payload_present.and_then(boolv),
                    validator_roles,
                    signature_count: signature_count.and_then(u64v),
                    committee_bits: committee_bits.clone(),
                };
                events.push(ctx.event(
                    Name::BeaconApiEthV2BeaconBlockElaboratedAttestation,
                    D::EthV2BeaconBlockElaboratedAttestation(att),
                    AD::EthV2BeaconBlockElaboratedAttestation(
                        cm::AdditionalEthV2BeaconBlockElaboratedAttestationData {
                            block: Some(id.clone()),
                            position_in_block: u64v(position as u64),
                            slot: ctx.slot_v2(slot),
                            epoch: ctx.epoch_v2(epoch),
                            source: Some(cm::AdditionalEthV1AttestationSourceV2Data {
                                epoch: ctx.epoch_v2(data.source.epoch.as_u64()),
                            }),
                            target: Some(cm::AdditionalEthV1AttestationTargetV2Data {
                                epoch: ctx.epoch_v2(target),
                            }),
                        },
                    ),
                ));
            }
        }
        Ok(events)
    }

    pub(super) async fn pq_attestation_summary(&self, block: &Block) -> Result<Vec<DecoratedEvent>> {
        if !block.block.fork_name_unchecked().izar_enabled() {
            return Ok(Vec::new());
        }
        let ctx = &*self.ctx;
        let block_slot = block.block.slot().as_u64();
        let mut roles = HashMap::new();
        let attestations = block.block.attestations();
        let mut signatures = 0u64;
        let mut core = DelaySummary::default();
        let mut orbit = DelaySummary::default();
        for &attestation in &attestations {
            let AttestationRef::Izar(a) = attestation else {
                bail!("pq block at slot {block_slot} carries a pre-pq attestation");
            };
            signatures += a.signature.len() as u64;
            let data = attestation.data();
            let target = data.target.epoch.as_u64();
            let delay = block_slot.saturating_sub(data.slot.as_u64());
            let committees = self.committee_attesters(attestation).await?;
            let roles = self.attesting_roles(&mut roles, block, target).await?;
            for validator in committees.iter().flat_map(|c| &c.validators) {
                match roles.role(*validator) {
                    Some(Roles::CORE) => core.add(delay),
                    Some(_) => orbit.add(delay),
                    None => {
                        bail!("validator {validator} attested at epoch {target} outside its attesting set")
                    }
                }
            }
        }
        let attester_slashing_signatures: u64 = block
            .block
            .attester_slashings()
            .iter()
            .map(|s| {
                (s.attestation_1().attesting_indices_len() + s.attestation_2().attesting_indices_len()) as u64
            })
            .sum();
        Ok(vec![ctx.event(
            Name::BeaconApiEthV2BeaconBlockPqAttestationSummary,
            D::EthV2BeaconBlockPqAttestationSummary(x::PqAttestationSummaryData {
                attestation_count: u64v(attestations.len() as u64),
                signature_count: u64v(signatures),
                core_signature_count: u64v(core.count),
                orbit_signature_count: u64v(orbit.count),
                attester_slashing_signature_count: u64v(attester_slashing_signatures),
                core_inclusion_delay_min: core.min.and_then(u64v),
                core_inclusion_delay_max: core.min.and(u64v(core.max)),
                core_inclusion_delay_sum: u64v(core.sum),
                orbit_inclusion_delay_min: orbit.min.and_then(u64v),
                orbit_inclusion_delay_max: orbit.min.and(u64v(orbit.max)),
                orbit_inclusion_delay_sum: u64v(orbit.sum),
            }),
            AD::EthV2BeaconBlockPqAttestationSummary(
                cm::AdditionalEthV2BeaconBlockPqAttestationSummaryData {
                    block: Some(ctx.block_identifier(block)),
                },
            ),
        )])
    }
}
