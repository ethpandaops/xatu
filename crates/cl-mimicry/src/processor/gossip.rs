use anyhow::{Context, Result, anyhow, bail};
use ssz::Encode;
use tree_hash::TreeHash;
use types::{AttestationData, BeaconBlockHeader};
use xatu_proto::xatu::{
    AttestingValidatorV2, EpochV2, PropagationV2, SlotV2,
    client_meta::{
        AdditionalData as AD, AdditionalLibP2pTraceDataColumnCompletedData,
        AdditionalLibP2pTraceGossipSubAggregateAndProofData,
        AdditionalLibP2pTraceGossipSubBeaconAttestationData,
        AdditionalLibP2pTraceGossipSubBeaconAttestationSourceData,
        AdditionalLibP2pTraceGossipSubBeaconAttestationTargetData,
        AdditionalLibP2pTraceGossipSubBeaconBlockData, AdditionalLibP2pTraceGossipSubBlobSidecarData,
        AdditionalLibP2pTraceGossipSubDataColumnSidecarData,
        AdditionalLibP2pTraceGossipSubExecutionPayloadBidData,
        AdditionalLibP2pTraceGossipSubExecutionPayloadEnvelopeData,
        AdditionalLibP2pTraceGossipSubMessagePayloadData,
        AdditionalLibP2pTraceGossipSubPartialDataColumnData,
        AdditionalLibP2pTraceGossipSubPartialDataColumnOutcomeData,
        AdditionalLibP2pTraceGossipSubPayloadAttestationMessageData,
        AdditionalLibP2pTraceGossipSubProposerPreferencesData,
    },
    decorated_event::Data as D,
    eth::v1::{
        AggregateAttestationAndProofV2, Attestation, AttestationDataV2, AttestationV2, Checkpoint,
        CheckpointV2, SignedAggregateAttestationAndProofV2,
    },
    event::Name,
    libp2p::{
        TraceEventMetadata,
        gossipsub::eth::{
            BeaconBlock, BlobSidecar, DataColumnCompleted, DataColumnSidecar, ExecutionPayloadBid,
            ExecutionPayloadEnvelope, MessagePayload, PartialDataColumn, PartialDataColumnOutcome,
            PayloadAttestationMessage, ProposerPreferences,
        },
    },
};

use super::{Emitted, Processor, single};
use crate::{
    event::{Gossip, GossipMeta, Payload, TraceEvent},
    ssz as wire,
    util::{boolv, diff_ms, hex0x, sv, u32v, u64v},
    wallclock::Window,
};

const TOPIC_EVENTS: [(&str, Name); 9] = [
    ("beacon_attestation", Name::Libp2pTraceGossipsubBeaconAttestation),
    ("beacon_block", Name::Libp2pTraceGossipsubBeaconBlock),
    ("blob_sidecar", Name::Libp2pTraceGossipsubBlobSidecar),
    (
        "beacon_aggregate_and_proof",
        Name::Libp2pTraceGossipsubAggregateAndProof,
    ),
    ("data_column_sidecar", Name::Libp2pTraceGossipsubDataColumnSidecar),
    (
        "execution_payload",
        Name::Libp2pTraceGossipsubExecutionPayloadEnvelope,
    ),
    (
        "execution_payload_bid",
        Name::Libp2pTraceGossipsubExecutionPayloadBid,
    ),
    (
        "payload_attestation_message",
        Name::Libp2pTraceGossipsubPayloadAttestationMessage,
    ),
    (
        "proposer_preferences",
        Name::Libp2pTraceGossipsubProposerPreferences,
    ),
];

pub(crate) fn map_gossip_topic(topic: &str) -> Option<Name> {
    let segment = topic.split('/').nth(3)?;
    if let Some((_, name)) = TOPIC_EVENTS.iter().find(|(k, _)| *k == segment) {
        return Some(*name);
    }
    TOPIC_EVENTS
        .iter()
        .filter(|(k, _)| segment.starts_with(k) && segment.as_bytes().get(k.len()) == Some(&b'_'))
        .max_by_key(|(k, _)| k.len())
        .map(|(_, n)| *n)
}

struct Common {
    wallclock_slot: SlotV2,
    wallclock_epoch: EpochV2,
    slot: SlotV2,
    epoch: EpochV2,
    propagation: PropagationV2,
}

impl Processor {
    fn common(&self, event: &TraceEvent, slot_number: u64) -> Common {
        let (ws, we) = self.wallclock.from_time(event.timestamp_ns);
        let slot = self.wallclock.slot(slot_number);
        let epoch = self.wallclock.epoch_of_slot(slot_number);
        Common {
            wallclock_slot: ws.slot_v2(),
            wallclock_epoch: we.epoch_v2(),
            slot: SlotV2 {
                number: u64v(slot_number),
                start_date_time: Some(slot.start()),
            },
            epoch: epoch.epoch_v2(),
            propagation: PropagationV2 {
                slot_start_diff: u64v(diff_ms(self.adjusted(event.timestamp_ns), slot.start_ns) as u64),
            },
        }
    }

    pub(super) fn handle_gossipsub_event(&self, event: &TraceEvent) -> Result<Vec<Emitted>> {
        if event.topic.is_empty() {
            bail!("missing topic in handleHermesGossipSubEvent event");
        }
        let Some(name) = map_gossip_topic(&event.topic) else {
            tracing::trace!(module = crate::MODULE, component = "processor", topic = %event.topic, "unsupported topic in handleHermesGossipSubEvent event");
            return Ok(Vec::new());
        };
        let e = &self.events;
        let enabled = match name {
            Name::Libp2pTraceGossipsubBeaconAttestation => e.gossip_sub_attestation_enabled,
            Name::Libp2pTraceGossipsubBeaconBlock => e.gossip_sub_beacon_block_enabled,
            Name::Libp2pTraceGossipsubBlobSidecar => e.gossip_sub_blob_sidecar_enabled,
            Name::Libp2pTraceGossipsubAggregateAndProof => e.gossip_sub_aggregate_and_proof_enabled,
            Name::Libp2pTraceGossipsubDataColumnSidecar => e.gossip_sub_data_column_sidecar_enabled,
            Name::Libp2pTraceGossipsubExecutionPayloadEnvelope => {
                e.gossip_sub_execution_payload_envelope_enabled
            }
            Name::Libp2pTraceGossipsubExecutionPayloadBid => e.gossip_sub_execution_payload_bid_enabled,
            Name::Libp2pTraceGossipsubPayloadAttestationMessage => {
                e.gossip_sub_payload_attestation_message_enabled
            }
            Name::Libp2pTraceGossipsubProposerPreferences => e.gossip_sub_proposer_preferences_enabled,
            _ => false,
        };
        if !self.gate(enabled, event, name) {
            return Ok(Vec::new());
        }
        let gossip = match &event.payload {
            Payload::Gossip(meta, g) => Some((meta, g)),
            _ => None,
        };
        let invalid = || anyhow!("invalid payload type for HandleMessage event");
        match name {
            Name::Libp2pTraceGossipsubBeaconAttestation => {
                let (meta, g) = gossip.ok_or_else(invalid)?;
                match g {
                    Gossip::Attestation(a) => self
                        .attestation(
                            event,
                            meta,
                            &a.data,
                            a.aggregation_bits.num_set_bits(),
                            a.aggregation_bits.iter().position(|b| b),
                            None,
                        )
                        .context("failed to handle gossipsub beacon attestation"),
                    Gossip::SingleAttestation(a) => self
                        .attestation(
                            event,
                            meta,
                            &a.data,
                            0,
                            None,
                            Some((a.committee_id, a.attester_index)),
                        )
                        .context("failed to handle gossipsub single beacon attestation"),
                    _ => Err(invalid()),
                }
            }
            Name::Libp2pTraceGossipsubBeaconBlock => {
                let (meta, g) = gossip
                    .ok_or_else(|| anyhow!("handleGossipBeaconBlock(): called with unknown block type"))?;
                self.beacon_block(event, meta, g)
                    .context("failed to handle gossipsub beacon block")
            }
            Name::Libp2pTraceGossipsubBlobSidecar => match gossip {
                Some((meta, Gossip::BlobSidecar(b))) => self.blob_sidecar(event, meta, b),
                _ => Err(invalid()),
            },
            Name::Libp2pTraceGossipsubAggregateAndProof => {
                let (meta, g) =
                    gossip.ok_or_else(|| anyhow!("unsupported payload type for aggregate and proof"))?;
                self.aggregate(event, meta, g)
                    .context("failed to handle gossipsub aggregate and proof")
            }
            Name::Libp2pTraceGossipsubDataColumnSidecar => match gossip {
                Some((meta, g @ (Gossip::DataColumnSidecar(_) | Gossip::DataColumnSidecarGloas(_)))) => {
                    self.data_column_sidecar(event, meta, g)
                }
                _ => Err(invalid()),
            },
            Name::Libp2pTraceGossipsubExecutionPayloadEnvelope => match gossip {
                Some((meta, Gossip::ExecutionPayloadEnvelope(env))) => {
                    self.execution_payload_envelope(event, meta, env)
                }
                _ => Err(invalid()),
            },
            Name::Libp2pTraceGossipsubExecutionPayloadBid => match gossip {
                Some((meta, Gossip::ExecutionPayloadBid(bid))) => {
                    self.execution_payload_bid(event, meta, bid)
                }
                _ => Err(invalid()),
            },
            Name::Libp2pTraceGossipsubPayloadAttestationMessage => match gossip {
                Some((meta, Gossip::PayloadAttestationMessage(m))) => {
                    self.payload_attestation_message(event, meta, m)
                }
                _ => Err(invalid()),
            },
            Name::Libp2pTraceGossipsubProposerPreferences => match gossip {
                Some((meta, Gossip::ProposerPreferences(p))) => self.proposer_preferences(event, meta, p),
                _ => Err(invalid()),
            },
            _ => Ok(Vec::new()),
        }
    }

    fn beacon_block(&self, event: &TraceEvent, meta: &GossipMeta, g: &Gossip) -> Result<Vec<Emitted>> {
        let (root, slot, proposer) = match g {
            Gossip::Phase0Block(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            Gossip::AltairBlock(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            Gossip::BellatrixBlock(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            Gossip::CapellaBlock(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            Gossip::DenebBlock(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            Gossip::ElectraBlock(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            Gossip::FuluBlock(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            Gossip::GloasBlock(b) => (
                b.message.tree_hash_root(),
                b.message.slot,
                b.message.proposer_index,
            ),
            _ => bail!("handleGossipBeaconBlock(): called with unknown block type"),
        };
        let data = BeaconBlock {
            slot: u64v(slot),
            block: sv(hex0x(root.as_slice())),
            proposer_index: u64v(proposer),
        };
        let c = self.common(event, slot);
        let extra = AdditionalLibP2pTraceGossipSubBeaconBlockData {
            epoch: Some(c.epoch),
            slot: Some(c.slot),
            wallclock_epoch: Some(c.wallclock_epoch),
            wallclock_slot: Some(c.wallclock_slot),
            propagation: Some(c.propagation),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
            message_size_compressed: None,
            message_size_uncompressed: None,
            message_size_source: None,
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubBeaconBlock(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubBeaconBlock,
            event,
            client,
            D::Libp2pTraceGossipsubBeaconBlock(data),
        ))
    }

    fn attestation(
        &self,
        event: &TraceEvent,
        meta: &GossipMeta,
        data: &AttestationData,
        set_bits: usize,
        first_bit: Option<usize>,
        single_attester: Option<(u64, u64)>,
    ) -> Result<Vec<Emitted>> {
        let slot_number = data.slot.as_u64();
        let attestation = Attestation {
            aggregation_bits: String::new(),
            data: Some(xatu_proto::xatu::eth::v1::AttestationData {
                slot: slot_number,
                index: data.index,
                beacon_block_root: hex0x(data.beacon_block_root.as_slice()),
                source: Some(Checkpoint {
                    epoch: data.source.epoch.as_u64(),
                    root: hex0x(data.source.root.as_slice()),
                }),
                target: Some(Checkpoint {
                    epoch: data.target.epoch.as_u64(),
                    root: hex0x(data.target.root.as_slice()),
                }),
            }),
            signature: String::new(),
        };
        let (ws, we) = self.wallclock.from_time(event.timestamp_ns);
        let slot = self.wallclock.slot(slot_number);
        let epoch = self.wallclock.epoch_of_slot(slot_number);
        let attesting_validator = match single_attester {
            Some((committee, index)) => Some(AttestingValidatorV2 {
                committee_index: u64v(committee),
                index: u64v(index),
            }),
            None if set_bits == 1 => first_bit.and_then(|pos| {
                self.duties
                    .validator_index(epoch.number, slot_number, data.index, pos as u64)
                    .ok()
                    .map(|index| AttestingValidatorV2 {
                        committee_index: u64v(data.index),
                        index: u64v(index),
                    })
            }),
            None => None,
        };
        let extra = AdditionalLibP2pTraceGossipSubBeaconAttestationData {
            source: Some(AdditionalLibP2pTraceGossipSubBeaconAttestationSourceData {
                epoch: Some(self.wallclock.epoch(data.source.epoch.as_u64()).epoch_v2()),
            }),
            target: Some(AdditionalLibP2pTraceGossipSubBeaconAttestationTargetData {
                epoch: Some(self.wallclock.epoch(data.target.epoch.as_u64()).epoch_v2()),
            }),
            slot: Some(slot.slot_v2()),
            epoch: Some(epoch.epoch_v2()),
            propagation: Some(PropagationV2 {
                slot_start_diff: u64v(diff_ms(self.adjusted(event.timestamp_ns), slot.start_ns) as u64),
            }),
            attesting_validator,
            wallclock_epoch: Some(we.epoch_v2()),
            wallclock_slot: Some(ws.slot_v2()),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubBeaconAttestation(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubBeaconAttestation,
            event,
            client,
            D::Libp2pTraceGossipsubBeaconAttestation(attestation),
        ))
    }

    fn aggregate(&self, event: &TraceEvent, meta: &GossipMeta, g: &Gossip) -> Result<Vec<Emitted>> {
        let (aggregator_index, bits, data, signature, index) = match g {
            Gossip::AggregateBase(a) => {
                let att = &a.message.aggregate;
                (
                    a.message.aggregator_index,
                    att.aggregation_bits.as_ssz_bytes(),
                    &att.data,
                    &att.signature,
                    att.data.index,
                )
            }
            Gossip::AggregateElectra(a) | Gossip::AggregateGloas(a) => {
                let att = &a.message.aggregate;
                (
                    a.message.aggregator_index,
                    att.aggregation_bits.as_ssz_bytes(),
                    &att.data,
                    &att.signature,
                    att.committee_bits.iter().position(|b| b).unwrap_or(0) as u64,
                )
            }
            _ => bail!("unsupported payload type for aggregate and proof"),
        };
        let slot_number = data.slot.as_u64();
        let aggregate = SignedAggregateAttestationAndProofV2 {
            message: Some(AggregateAttestationAndProofV2 {
                aggregator_index: u64v(aggregator_index),
                aggregate: Some(AttestationV2 {
                    aggregation_bits: hex0x(&bits),
                    data: Some(AttestationDataV2 {
                        slot: u64v(slot_number),
                        index: u64v(index),
                        beacon_block_root: hex0x(data.beacon_block_root.as_slice()),
                        source: Some(CheckpointV2 {
                            epoch: u64v(data.source.epoch.as_u64()),
                            root: hex0x(data.source.root.as_slice()),
                        }),
                        target: Some(CheckpointV2 {
                            epoch: u64v(data.target.epoch.as_u64()),
                            root: hex0x(data.target.root.as_slice()),
                        }),
                        original_data_index: None,
                    }),
                    signature: hex0x(signature),
                }),
            }),
        };
        let (ws, we) = self.wallclock.from_time(event.timestamp_ns);
        let slot = self.wallclock.slot(slot_number);
        let epoch = self.wallclock.epoch_of_slot(slot_number);
        let diff = diff_ms(self.adjusted(event.timestamp_ns), slot.start_ns);
        let extra = AdditionalLibP2pTraceGossipSubAggregateAndProofData {
            epoch: Some(epoch.epoch_v2()),
            slot: Some(SlotV2 {
                number: u64v(slot_number),
                start_date_time: Some(slot.start()),
            }),
            wallclock_epoch: Some(we.epoch_v2()),
            wallclock_slot: Some(ws.slot_v2()),
            propagation: Some(PropagationV2 {
                slot_start_diff: u64v(if diff > 0 { diff as u64 } else { 0 }),
            }),
            aggregator_index: u64v(aggregator_index),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
            message_size_compressed: None,
            message_size_uncompressed: None,
            message_size_source: None,
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubAggregateAndProof(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubAggregateAndProof,
            event,
            client,
            D::Libp2pTraceGossipsubAggregateAndProof(aggregate),
        ))
    }

    fn blob_sidecar(
        &self,
        event: &TraceEvent,
        meta: &GossipMeta,
        b: &wire::BlobSidecar,
    ) -> Result<Vec<Emitted>> {
        let header = &b.signed_block_header.message;
        let slot_number = header.slot.as_u64();
        let data = BlobSidecar {
            index: u64v(b.index),
            slot: u64v(slot_number),
            proposer_index: u64v(header.proposer_index),
            state_root: sv(hex0x(header.state_root.as_slice())),
            parent_root: sv(hex0x(header.parent_root.as_slice())),
            block_root: sv(hex0x(header_root(header).as_slice())),
        };
        let c = self.common(event, slot_number);
        let extra = AdditionalLibP2pTraceGossipSubBlobSidecarData {
            wallclock_slot: Some(c.wallclock_slot),
            wallclock_epoch: Some(c.wallclock_epoch),
            epoch: Some(c.epoch),
            slot: Some(c.slot),
            propagation: Some(c.propagation),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubBlobSidecar(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubBlobSidecar,
            event,
            client,
            D::Libp2pTraceGossipsubBlobSidecar(data),
        ))
    }

    fn data_column_sidecar(&self, event: &TraceEvent, meta: &GossipMeta, g: &Gossip) -> Result<Vec<Emitted>> {
        let (data, slot_number) = match g {
            Gossip::DataColumnSidecarGloas(s) => (
                DataColumnSidecar {
                    index: u64v(s.index),
                    slot: u64v(s.slot),
                    block_root: sv(hex0x(s.beacon_block_root.as_slice())),
                    ..Default::default()
                },
                s.slot,
            ),
            Gossip::DataColumnSidecar(s) => {
                let header = &s.signed_block_header.message;
                (
                    DataColumnSidecar {
                        index: u64v(s.index),
                        slot: u64v(header.slot.as_u64()),
                        proposer_index: u64v(header.proposer_index),
                        state_root: sv(hex0x(header.state_root.as_slice())),
                        parent_root: sv(hex0x(header.parent_root.as_slice())),
                        block_root: sv(hex0x(header_root(header).as_slice())),
                        kzg_commitments_count: u32v(s.kzg_commitments.len() as u32),
                    },
                    header.slot.as_u64(),
                )
            }
            _ => bail!("handleGossipDataColumnSidecar() called with nil data column sidecar"),
        };
        let c = self.common(event, slot_number);
        let extra = AdditionalLibP2pTraceGossipSubDataColumnSidecarData {
            wallclock_slot: Some(c.wallclock_slot),
            wallclock_epoch: Some(c.wallclock_epoch),
            epoch: Some(c.epoch),
            slot: Some(c.slot),
            propagation: Some(c.propagation),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubDataColumnSidecar(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubDataColumnSidecar,
            event,
            client,
            D::Libp2pTraceGossipsubDataColumnSidecar(data),
        ))
    }

    fn execution_payload_envelope(
        &self,
        event: &TraceEvent,
        meta: &GossipMeta,
        env: &wire::SignedExecutionPayloadEnvelope,
    ) -> Result<Vec<Emitted>> {
        let m = &env.message;
        let slot_number = m.payload.slot_number;
        let data = ExecutionPayloadEnvelope {
            slot: u64v(slot_number),
            builder_index: u64v(m.builder_index),
            beacon_block_root: sv(hex0x(m.beacon_block_root.as_slice())),
            block_hash: sv(hex0x(m.payload.block_hash.as_slice())),
            state_root: sv(hex0x(m.payload.state_root.as_slice())),
        };
        let c = self.common(event, slot_number);
        let extra = AdditionalLibP2pTraceGossipSubExecutionPayloadEnvelopeData {
            wallclock_slot: Some(c.wallclock_slot),
            wallclock_epoch: Some(c.wallclock_epoch),
            epoch: Some(c.epoch),
            slot: Some(c.slot),
            propagation: Some(c.propagation),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
            message_size_compressed: None,
            message_size_uncompressed: None,
            message_size_source: None,
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubExecutionPayloadEnvelope(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubExecutionPayloadEnvelope,
            event,
            client,
            D::Libp2pTraceGossipsubExecutionPayloadEnvelope(data),
        ))
    }

    fn execution_payload_bid(
        &self,
        event: &TraceEvent,
        meta: &GossipMeta,
        bid: &wire::SignedExecutionPayloadBid,
    ) -> Result<Vec<Emitted>> {
        let b = &bid.message;
        let data = ExecutionPayloadBid {
            slot: u64v(b.slot),
            builder_index: u64v(b.builder_index),
            block_hash: sv(hex0x(b.block_hash.as_slice())),
            parent_block_hash: sv(hex0x(b.parent_block_hash.as_slice())),
            value: u64v(b.value),
            execution_payment: u64v(b.execution_payment),
            fee_recipient: sv(hex0x(&b.fee_recipient)),
            gas_limit: u64v(b.gas_limit),
            blob_kzg_commitment_count: u32v(b.blob_kzg_commitments.len() as u32),
        };
        let c = self.common(event, b.slot);
        let extra = AdditionalLibP2pTraceGossipSubExecutionPayloadBidData {
            wallclock_slot: Some(c.wallclock_slot),
            wallclock_epoch: Some(c.wallclock_epoch),
            epoch: Some(c.epoch),
            slot: Some(c.slot),
            propagation: Some(c.propagation),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubExecutionPayloadBid(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubExecutionPayloadBid,
            event,
            client,
            D::Libp2pTraceGossipsubExecutionPayloadBid(data),
        ))
    }

    fn payload_attestation_message(
        &self,
        event: &TraceEvent,
        meta: &GossipMeta,
        msg: &wire::PayloadAttestationMessage,
    ) -> Result<Vec<Emitted>> {
        let d = &msg.data;
        let data = PayloadAttestationMessage {
            slot: u64v(d.slot),
            validator_index: u64v(msg.validator_index),
            beacon_block_root: sv(hex0x(d.beacon_block_root.as_slice())),
            payload_present: boolv(d.payload_present),
            blob_data_available: boolv(d.blob_data_available),
        };
        let c = self.common(event, d.slot);
        let extra = AdditionalLibP2pTraceGossipSubPayloadAttestationMessageData {
            wallclock_slot: Some(c.wallclock_slot),
            wallclock_epoch: Some(c.wallclock_epoch),
            epoch: Some(c.epoch),
            slot: Some(c.slot),
            propagation: Some(c.propagation),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubPayloadAttestationMessage(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubPayloadAttestationMessage,
            event,
            client,
            D::Libp2pTraceGossipsubPayloadAttestationMessage(data),
        ))
    }

    fn proposer_preferences(
        &self,
        event: &TraceEvent,
        meta: &GossipMeta,
        prefs: &wire::SignedProposerPreferences,
    ) -> Result<Vec<Emitted>> {
        let p = &prefs.message;
        let data = ProposerPreferences {
            slot: u64v(p.proposal_slot),
            validator_index: u64v(p.validator_index),
            fee_recipient: sv(hex0x(&p.fee_recipient)),
            target_gas_limit: u64v(p.target_gas_limit),
        };
        let c = self.common(event, p.proposal_slot);
        let extra = AdditionalLibP2pTraceGossipSubProposerPreferencesData {
            wallclock_slot: Some(c.wallclock_slot),
            wallclock_epoch: Some(c.wallclock_epoch),
            epoch: Some(c.epoch),
            slot: Some(c.slot),
            propagation: Some(c.propagation),
            metadata: Some(trace_meta(meta)),
            topic: sv(meta.topic.clone()),
            message_size: u32v(meta.msg_size as u32),
            message_id: sv(meta.msg_id.clone()),
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubProposerPreferences(extra));
        single(self.decorated(
            Name::Libp2pTraceGossipsubProposerPreferences,
            event,
            client,
            D::Libp2pTraceGossipsubProposerPreferences(data),
        ))
    }

    pub(super) fn handle_message_payload_event(&self, event: &TraceEvent) -> Result<Vec<Emitted>> {
        let name = Name::Libp2pTraceGossipsubMessagePayload;
        if !self.gate(self.events.gossip_sub_message_payload_enabled, event, name) {
            return Ok(Vec::new());
        }
        let Payload::MessagePayload(p) = &event.payload else {
            bail!("invalid payload type for GOSSIPSUB_MESSAGE_PAYLOAD event");
        };
        let data = MessagePayload {
            data: p.data.clone(),
            outcome: sv(p.outcome.clone()),
            reject_reason: sv(p.reject_reason.clone()),
        };
        let (ws, we) = self.wallclock.from_time(event.timestamp_ns);
        let extra = AdditionalLibP2pTraceGossipSubMessagePayloadData {
            wallclock_slot: Some(ws.slot_v2()),
            wallclock_epoch: Some(we.epoch_v2()),
            metadata: Some(trace_meta(&p.meta)),
            topic: sv(p.meta.topic.clone()),
            message_size: u32v(p.meta.msg_size as u32),
            message_id: sv(p.meta.msg_id.clone()),
        };
        let client = self.meta_with(AD::Libp2pTraceGossipsubMessagePayload(extra));
        single(self.decorated(name, event, client, D::Libp2pTraceGossipsubMessagePayload(data)))
    }

    fn partial_block_slot(
        &self,
        slot_number: u64,
        event: &TraceEvent,
    ) -> (Option<SlotV2>, Option<EpochV2>, Option<PropagationV2>) {
        if slot_number == 0 {
            return (None, None, None);
        }
        let slot: Window = self.wallclock.slot(slot_number);
        let epoch = self.wallclock.epoch_of_slot(slot_number);
        (
            Some(slot.slot_v2()),
            Some(epoch.epoch_v2()),
            Some(PropagationV2 {
                slot_start_diff: u64v(diff_ms(self.adjusted(event.timestamp_ns), slot.start_ns) as u64),
            }),
        )
    }

    pub(super) fn handle_partial_event(&self, event: &TraceEvent) -> Result<Vec<Emitted>> {
        let e = &self.events;
        let partial_topic = |t: &str| {
            if t.is_empty() {
                event.topic.clone()
            } else {
                t.to_string()
            }
        };
        let (ws, we) = self.wallclock.from_time(event.timestamp_ns);
        match event.kind.as_str() {
            "GOSSIPSUB_PARTIAL_DATA_COLUMN" => {
                let name = Name::Libp2pTraceGossipsubPartialDataColumn;
                if !self.gate(e.gossip_sub_partial_data_column_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::PartialDataColumn(p) = &event.payload else {
                    bail!("invalid payload type for GOSSIPSUB_PARTIAL_DATA_COLUMN event");
                };
                let (slot, epoch, propagation) = self.partial_block_slot(p.slot, event);
                let extra = AdditionalLibP2pTraceGossipSubPartialDataColumnData {
                    epoch,
                    slot,
                    wallclock_epoch: Some(we.epoch_v2()),
                    wallclock_slot: Some(ws.slot_v2()),
                    propagation,
                    metadata: Some(trace_meta(&p.meta)),
                    topic: sv(partial_topic(&p.meta.topic)),
                    message_size: u32v(p.meta.msg_size as u32),
                };
                let data = PartialDataColumn {
                    direction: sv(p.direction.clone()),
                    capture_point: sv(p.capture_point.clone()),
                    group_id: sv(p.group_id.clone()),
                    group_version: u32v(p.group_version),
                    block_root: sv(p.block_root.clone()),
                    column_index: u64v(p.column_index),
                    has_message: boolv(p.has_message),
                    cells_count: u32v(p.cells_count),
                    cells_bitmap: sv(p.cells_bitmap.clone()),
                    bitmap_length: u32v(p.bitmap_length),
                    has_header: boolv(p.has_header),
                    kzg_commitments_count: u32v(p.kzg_commitments_count),
                    proposer_index: u64v(p.proposer_index),
                    has_metadata: boolv(p.has_metadata),
                    metadata_size: u32v(p.metadata_size),
                    metadata_available_count: u32v(p.metadata_available_count),
                    metadata_requests_count: u32v(p.metadata_requests_count),
                    metadata_available: sv(p.metadata_available.clone()),
                    metadata_requests: sv(p.metadata_requests.clone()),
                };
                let client = self.meta_with(AD::Libp2pTraceGossipsubPartialDataColumn(extra));
                single(self.decorated(
                    name,
                    event,
                    client,
                    D::Libp2pTraceGossipsubPartialDataColumn(data),
                ))
            }
            "GOSSIPSUB_PARTIAL_DATA_COLUMN_OUTCOME" => {
                let name = Name::Libp2pTraceGossipsubPartialDataColumnOutcome;
                if !self.gate(e.gossip_sub_partial_data_column_outcome_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::PartialDataColumnOutcome(p) = &event.payload else {
                    bail!("invalid payload type for GOSSIPSUB_PARTIAL_DATA_COLUMN_OUTCOME event");
                };
                let (slot, epoch, _) = self.partial_block_slot(p.slot, event);
                let extra = AdditionalLibP2pTraceGossipSubPartialDataColumnOutcomeData {
                    epoch,
                    slot,
                    wallclock_epoch: Some(we.epoch_v2()),
                    wallclock_slot: Some(ws.slot_v2()),
                    metadata: Some(trace_meta(&p.meta)),
                    topic: sv(partial_topic(&p.meta.topic)),
                };
                let data = PartialDataColumnOutcome {
                    group_id: sv(p.group_id.clone()),
                    block_root: sv(p.block_root.clone()),
                    column_index: u64v(p.column_index),
                    stage: sv(p.stage.clone()),
                    outcome: sv(p.outcome.clone()),
                    reason: sv(p.reason.clone()),
                    cells_count: u32v(p.cells_count),
                    new_cells_count: u32v(p.new_cells_count),
                };
                let client = self.meta_with(AD::Libp2pTraceGossipsubPartialDataColumnOutcome(extra));
                single(self.decorated(
                    name,
                    event,
                    client,
                    D::Libp2pTraceGossipsubPartialDataColumnOutcome(data),
                ))
            }
            "DATA_COLUMN_COMPLETED" => {
                let name = Name::Libp2pTraceDataColumnCompleted;
                if !self.gate(e.data_column_completed_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::DataColumnCompleted(p) = &event.payload else {
                    bail!("invalid payload type for DATA_COLUMN_COMPLETED event");
                };
                let (slot, epoch, propagation) = self.partial_block_slot(p.slot, event);
                let extra = AdditionalLibP2pTraceDataColumnCompletedData {
                    epoch,
                    slot,
                    wallclock_epoch: Some(we.epoch_v2()),
                    wallclock_slot: Some(ws.slot_v2()),
                    propagation,
                    topic: sv(partial_topic(&p.meta.topic)),
                    metadata: if p.meta.peer_id.is_empty() {
                        None
                    } else {
                        Some(trace_meta(&p.meta))
                    },
                };
                let data = DataColumnCompleted {
                    block_root: sv(p.block_root.clone()),
                    column_index: u64v(p.column_index),
                    completed_via: sv(p.completed_via.clone()),
                    cells_total: u32v(p.cells_total),
                    cells_from_gossip: u32v(p.cells_from_gossip),
                    cells_from_el: u32v(p.cells_from_el),
                    contributing_peers: u32v(p.contributing_peers),
                    kzg_commitments_count: u32v(p.kzg_commitments_count),
                };
                let client = self.meta_with(AD::Libp2pTraceDataColumnCompleted(extra));
                single(self.decorated(name, event, client, D::Libp2pTraceDataColumnCompleted(data)))
            }
            other => bail!("unsupported partial data column event type {other:?}"),
        }
    }
}

fn trace_meta(meta: &GossipMeta) -> TraceEventMetadata {
    TraceEventMetadata {
        peer_id: sv(meta.peer_id.clone()),
    }
}

fn header_root(header: &BeaconBlockHeader) -> types::Hash256 {
    header.tree_hash_root()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_gossip_topics() {
        assert_eq!(
            map_gossip_topic("/eth2/abcd/execution_payload_bid/ssz_snappy"),
            Some(Name::Libp2pTraceGossipsubExecutionPayloadBid)
        );
        assert_eq!(
            map_gossip_topic("/eth2/abcd/execution_payload/ssz_snappy"),
            Some(Name::Libp2pTraceGossipsubExecutionPayloadEnvelope)
        );
        assert_eq!(
            map_gossip_topic("/eth2/abcd/beacon_attestation_12/ssz_snappy"),
            Some(Name::Libp2pTraceGossipsubBeaconAttestation)
        );
        assert_eq!(map_gossip_topic("/eth2/abcd/voluntary_exit/ssz_snappy"), None);
        assert_eq!(map_gossip_topic("/eth2/abcd"), None);
    }
}
