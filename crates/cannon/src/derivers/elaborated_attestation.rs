use anyhow::{Context, Result, anyhow};
use types::AttestationRef;
use xatu_proto::xatu::{
    DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::v1,
    event::Name,
};

use super::Deriver;
use crate::{
    beacon::{Block, E},
    convert::{root, ssz_hex},
    util::{boolv, u64v},
};

impl Deriver {
    pub(super) async fn elaborated_attestations(&self, block: &Block) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let beacon = &ctx.beacon;
        let spe = ctx.slots_per_epoch();
        let id = ctx.block_identifier(block);
        let mut events = Vec::new();
        let attestations: Vec<AttestationRef<'_, E>> = block.block.attestations();
        for (position, attestation) in attestations.into_iter().enumerate() {
            let data = attestation.data();
            let slot = data.slot.as_u64();
            let epoch = slot / spe;
            let signature = attestation.signature().map_or_default(ssz_hex);
            let mut push = |index: u64, validators: Vec<u64>, payload_present: Option<bool>| {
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
                            epoch: u64v(data.target.epoch.as_u64()),
                            root: root(&data.target.root),
                        }),
                        original_data_index: None,
                    }),
                    validator_indexes: validators.into_iter().filter_map(u64v).collect(),
                    payload_present: payload_present.and_then(boolv),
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
                                epoch: ctx.epoch_v2(data.target.epoch.as_u64()),
                            }),
                        },
                    ),
                ));
            };
            let (committee_bits, payload_present): (Option<Vec<bool>>, _) = match attestation {
                AttestationRef::Base(_) => (None, None),
                AttestationRef::Electra(a) => (Some(a.committee_bits.iter().collect()), None),
                AttestationRef::Gloas(a) => (Some(a.committee_bits.iter().collect()), Some(data.index == 1)),
                AttestationRef::Pq(a) => (Some(a.committee_bits.iter().collect()), Some(data.index == 1)),
            };
            let aggregation_bit = |i: usize| match attestation {
                AttestationRef::Base(a) => a.aggregation_bits.get(i).unwrap_or(false),
                AttestationRef::Electra(a) => a.aggregation_bits.get(i).unwrap_or(false),
                AttestationRef::Gloas(a) => a.aggregation_bits.get(i).unwrap_or(false),
                AttestationRef::Pq(a) => a.aggregation_bits.get(i).unwrap_or(false),
            };
            match (attestation, committee_bits) {
                (AttestationRef::Base(a), _) => {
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
                    push(data.index, validators, None);
                }
                (_, None) => {}
                (_, Some(committee_bits)) => {
                    let committees = beacon
                        .fetch_beacon_committee(epoch)
                        .await
                        .context("failed to get committees for epoch")?;
                    let mut offset = 0usize;
                    for (committee_index, set) in committee_bits.into_iter().enumerate() {
                        if !set {
                            continue;
                        }
                        let committee = committees
                            .iter()
                            .find(|c| c.slot.as_u64() == slot && c.index == committee_index as u64)
                            .ok_or_else(|| anyhow!("committee {committee_index} in slot {slot} not found"))?;
                        let mut validators = Vec::new();
                        for (i, v) in committee.validators.iter().enumerate() {
                            if aggregation_bit(offset + i) {
                                validators.push(*v);
                            }
                        }
                        push(committee_index as u64, validators, payload_present);
                        offset += committee.validators.len();
                    }
                }
            }
        }
        Ok(events)
    }
}
