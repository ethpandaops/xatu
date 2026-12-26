use std::time::SystemTime;

use eth2::types::{
    BlockGossip, SseBlobSidecar, SseBlock, SseExecutionPayload, SseExecutionPayloadAvailable,
    SseExecutionPayloadGossip, SseFinalizedCheckpoint, SseHead,
};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use ssz::Encode;
use types::{
    AttestationData, ExecutionPayloadBid, Hash256, PayloadAttestationData, ProposerPreferences,
    SignedContributionAndProof, SignedVoluntaryExit,
};
use xatu_common::bytes::hex0x;
use xatu_ethereum::wallclock::Wallclock;
use xatu_proto::{
    pbjson_types::UInt32Value,
    wrappers::u64v,
    xatu::{
        AttestingValidatorV2, ClientMeta, DecoratedEvent,
        client_meta::{
            AdditionalData, AdditionalEthV1AttestationSourceV2Data, AdditionalEthV1AttestationTargetV2Data,
            AdditionalEthV1EventsAttestationV2Data, AdditionalEthV1EventsBlobSidecarData,
            AdditionalEthV1EventsBlockGossipData, AdditionalEthV1EventsBlockV2Data,
            AdditionalEthV1EventsChainReorgV2Data,
            AdditionalEthV1EventsContributionAndProofContributionV2Data,
            AdditionalEthV1EventsContributionAndProofV2Data, AdditionalEthV1EventsDataColumnSidecarData,
            AdditionalEthV1EventsExecutionPayloadAvailableData, AdditionalEthV1EventsExecutionPayloadBidData,
            AdditionalEthV1EventsExecutionPayloadData, AdditionalEthV1EventsExecutionPayloadGossipData,
            AdditionalEthV1EventsFastConfirmationData, AdditionalEthV1EventsFinalizedCheckpointV2Data,
            AdditionalEthV1EventsHeadV2Data, AdditionalEthV1EventsHeadV3Data,
            AdditionalEthV1EventsPayloadAttestationData, AdditionalEthV1EventsProposerPreferencesData,
            AdditionalEthV1EventsVoluntaryExitV2Data,
        },
        decorated_event::Data,
        eth::v1 as ev1,
        event::Name,
    },
};

use crate::{
    beacon::{BeaconNode, Spec},
    block,
    hexfmt::{prefixed_or_empty, trimmed},
};

/// When an event was observed, already shifted by the NTP correction, and that
/// correction in milliseconds (0 when the time was not corrected).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stamp {
    pub(crate) at: SystemTime,
    pub(crate) drift_ms: i64,
}

impl Stamp {
    pub(crate) fn corrected(local: SystemTime, drift_ms: i64) -> Self {
        Self {
            at: shift(local, drift_ms),
            drift_ms,
        }
    }

    pub(crate) const fn uncorrected(at: SystemTime) -> Self {
        Self { at, drift_ms: 0 }
    }
}

pub(crate) fn shift(t: SystemTime, drift_ms: i64) -> SystemTime {
    let by = std::time::Duration::from_millis(drift_ms.unsigned_abs());
    if drift_ms >= 0 { t + by } else { t - by }
}

pub(crate) struct Converted {
    pub(crate) name: Name,
    pub(crate) data: Data,
    pub(crate) extra: Option<AdditionalData>,
}

pub(crate) fn decorate(c: Converted, now: SystemTime, mut meta: ClientMeta) -> DecoratedEvent {
    meta.additional_data = c.extra;
    DecoratedEvent::new(c.name, now, meta, c.data)
}

pub(crate) fn root(h: &Hash256) -> String {
    hex0x(h.as_slice())
}

#[expect(clippy::unnecessary_wraps, reason = "builds optional proto message fields")]
fn checkpoint(c: &types::Checkpoint) -> Option<ev1::CheckpointV2> {
    Some(ev1::CheckpointV2 {
        epoch: u64v(c.epoch.as_u64()),
        root: root(&c.root),
    })
}

pub(crate) fn attestation_data(d: &AttestationData) -> ev1::AttestationDataV2 {
    ev1::AttestationDataV2 {
        slot: u64v(d.slot.as_u64()),
        index: u64v(d.index),
        beacon_block_root: root(&d.beacon_block_root),
        source: checkpoint(&d.source),
        target: checkpoint(&d.target),
        original_data_index: None,
    }
}

fn attestation_extra(
    w: &Wallclock,
    now: SystemTime,
    d: &AttestationData,
    attesting: Option<AttestingValidatorV2>,
) -> AdditionalEthV1EventsAttestationV2Data {
    let slot = d.slot.as_u64();
    AdditionalEthV1EventsAttestationV2Data {
        slot: Some(w.slot_v2(slot, true)),
        epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
        propagation: Some(w.propagation(now, slot)),
        target: Some(AdditionalEthV1AttestationTargetV2Data {
            epoch: Some(w.epoch_v2(d.target.epoch.as_u64())),
        }),
        source: Some(AdditionalEthV1AttestationSourceV2Data {
            epoch: Some(w.epoch_v2(d.source.epoch.as_u64())),
        }),
        attesting_validator: attesting,
    }
}

// Lighthouse's `Attestation`/`SingleAttestation` decompress the BLS signature on deserialisation (about 35µs
// per event); only the hex signature is kept.
#[derive(Debug, Deserialize)]
pub(crate) struct RawAttestation {
    #[serde(default)]
    aggregation_bits: Option<String>,
    data: AttestationData,
    #[serde(default)]
    signature: Option<RawSignature>,
    #[serde(default)]
    committee_bits: Option<String>,
    #[serde(default, deserialize_with = "opt_quoted_u64")]
    committee_index: Option<u64>,
    #[serde(default, deserialize_with = "opt_quoted_u64")]
    attester_index: Option<u64>,
}

/// A BLS signature, or the XMSS signatures of the participants of a PQ attestation.
#[derive(Debug, Deserialize, Hash)]
#[serde(untagged)]
enum RawSignature {
    One(String),
    Each(Vec<String>),
}

fn decode_hex(s: &str, what: &str) -> anyhow::Result<Vec<u8>> {
    hex::decode(s.strip_prefix("0x").unwrap_or(s)).map_err(|e| anyhow::anyhow!("invalid {what}: {e}"))
}

const BLS_SIGNATURE_LEN: usize = 96;

const XMSS_SIGNATURE_LEN: usize = 2264;

fn signature_hex(s: &str, lengths: &[usize]) -> anyhow::Result<String> {
    let digits = s.strip_prefix("0x").unwrap_or(s);
    if !digits.len().is_multiple_of(2) || !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
        anyhow::bail!("invalid signature: not a hex string");
    }
    if !lengths.contains(&(digits.len() / 2)) {
        anyhow::bail!("incorrect length {} for signature", digits.len() / 2);
    }
    Ok(format!("0x{}", digits.to_ascii_lowercase()))
}

impl RawAttestation {
    pub(crate) fn is_single(&self) -> bool {
        self.attester_index.is_some()
    }

    pub(crate) fn dedup_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let hex = |s: &Option<String>| s.as_deref().map(str::to_ascii_lowercase);
        let mut h = std::hash::DefaultHasher::new();
        hex(&self.aggregation_bits).hash(&mut h);
        self.data.hash(&mut h);
        match &self.signature {
            Some(RawSignature::One(s)) => Some(s.to_ascii_lowercase()).hash(&mut h),
            Some(RawSignature::Each(each)) => each
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .hash(&mut h),
            None => None::<String>.hash(&mut h),
        }
        hex(&self.committee_bits).hash(&mut h);
        self.committee_index.hash(&mut h);
        self.attester_index.hash(&mut h);
        h.finish()
    }
}

pub(crate) fn attestation(
    beacon: &BeaconNode,
    w: &Wallclock,
    now: SystemTime,
    a: &RawAttestation,
) -> anyhow::Result<Converted> {
    let bits = decode_hex(
        a.aggregation_bits
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("aggregation bits missing"))?,
        "aggregation bits",
    )?;
    let last = bits.last().copied().unwrap_or_default();
    if last == 0 {
        anyhow::bail!("invalid aggregation bits");
    }
    let length = (bits.len() - 1) * 8 + (7 - last.leading_zeros() as usize);
    let set: Vec<usize> = (0..length)
        .filter(|i| bits[i / 8] & (1 << (i % 8)) != 0)
        .collect();
    let electra = a.committee_bits.is_some();
    let signature = match &a.signature {
        Some(RawSignature::One(s)) => signature_hex(s, &[BLS_SIGNATURE_LEN])?,
        Some(RawSignature::Each(each)) if electra => {
            for s in each {
                signature_hex(s, &[XMSS_SIGNATURE_LEN])?;
            }
            String::new()
        }
        _ => anyhow::bail!("signature missing"),
    };
    let d = &a.data;
    let attesting = if set.len() == 1 {
        let pos = set[0] as u64;
        let epoch = w.epoch_of_slot(d.slot.as_u64());
        beacon
            .validator_index(epoch, d.slot.as_u64(), d.index, pos)
            .map(|index| AttestingValidatorV2 {
                committee_index: u64v(pos),
                index: u64v(index),
            })
    } else {
        None
    };
    Ok(Converted {
        name: Name::BeaconApiEthV1EventsAttestationV2,
        data: Data::EthV1EventsAttestationV2(ev1::AttestationV2 {
            aggregation_bits: prefixed_or_empty(&bits),
            signature: if electra {
                String::new()
            } else {
                trimmed(signature)
            },
            data: Some(attestation_data(d)),
        }),
        extra: Some(AdditionalData::EthV1EventsAttestationV2(attestation_extra(
            w, now, d, attesting,
        ))),
    })
}

pub(crate) fn single_attestation(
    w: &Wallclock,
    now: SystemTime,
    a: &RawAttestation,
) -> anyhow::Result<Converted> {
    let Some(RawSignature::One(signature)) = &a.signature else {
        anyhow::bail!("signature missing");
    };
    signature_hex(signature, &[BLS_SIGNATURE_LEN, XMSS_SIGNATURE_LEN])?;
    let attesting = AttestingValidatorV2 {
        committee_index: u64v(a.committee_index.unwrap_or_default()),
        index: u64v(a.attester_index.unwrap_or_default()),
    };
    Ok(Converted {
        name: Name::BeaconApiEthV1EventsAttestationV2,
        data: Data::EthV1EventsAttestationV2(ev1::AttestationV2 {
            aggregation_bits: String::new(),
            signature: String::new(),
            data: Some(attestation_data(&a.data)),
        }),
        extra: Some(AdditionalData::EthV1EventsAttestationV2(attestation_extra(
            w,
            now,
            &a.data,
            Some(attesting),
        ))),
    })
}

pub(crate) fn head(w: &Wallclock, now: SystemTime, h: &SseHead) -> Converted {
    let slot = h.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsHeadV2,
        data: Data::EthV1EventsHeadV2(ev1::EventHeadV2 {
            slot: u64v(slot),
            block: root(&h.block),
            state: root(&h.state),
            epoch_transition: h.epoch_transition,
            previous_duty_dependent_root: root(&h.previous_duty_dependent_root),
            current_duty_dependent_root: root(&h.current_duty_dependent_root),
            execution_optimistic: h.execution_optimistic,
        }),
        extra: Some(AdditionalData::EthV1EventsHeadV2(
            AdditionalEthV1EventsHeadV2Data {
                slot: Some(w.slot_v2(slot, false)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    }
}

pub(crate) fn block(w: &Wallclock, now: SystemTime, b: &SseBlock) -> Converted {
    let slot = b.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsBlockV2,
        data: Data::EthV1EventsBlockV2(ev1::EventBlockV2 {
            slot: u64v(slot),
            block: root(&b.block),
            execution_optimistic: b.execution_optimistic,
            builder_index: b.builder_index.as_ref().and_then(|q| u64v(q.value)),
            block_hash: b
                .block_hash
                .map_or_else(String::new, |h| hex0x(h.into_root().as_slice())),
        }),
        extra: Some(AdditionalData::EthV1EventsBlockV2(
            AdditionalEthV1EventsBlockV2Data {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    }
}

pub(crate) fn block_gossip(w: &Wallclock, now: SystemTime, b: &BlockGossip) -> Converted {
    let slot = b.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsBlockGossip,
        data: Data::EthV1EventsBlockGossip(ev1::EventBlockGossip {
            slot: u64v(slot),
            block: root(&b.block),
        }),
        extra: Some(AdditionalData::EthV1EventsBlockGossip(
            AdditionalEthV1EventsBlockGossipData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    }
}

pub(crate) fn finalized_checkpoint(w: &Wallclock, f: &SseFinalizedCheckpoint) -> Converted {
    let epoch = f.epoch.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsFinalizedCheckpointV2,
        data: Data::EthV1EventsFinalizedCheckpointV2(ev1::EventFinalizedCheckpointV2 {
            epoch: u64v(epoch),
            state: root(&f.state),
            block: root(&f.block),
            execution_optimistic: f.execution_optimistic,
        }),
        extra: Some(AdditionalData::EthV1EventsFinalizedCheckpointV2(
            AdditionalEthV1EventsFinalizedCheckpointV2Data {
                epoch: Some(w.epoch_v2(epoch)),
            },
        )),
    }
}

fn wallclock_now(w: &Wallclock) -> (xatu_proto::xatu::SlotV2, xatu_proto::xatu::EpochV2) {
    let slot = w.current_slot();
    (w.slot_v2(slot, true), w.epoch_v2(w.epoch_of_slot(slot)))
}

pub(crate) fn voluntary_exit(w: &Wallclock, e: &SignedVoluntaryExit) -> Converted {
    let epoch = e.message.epoch.as_u64();
    let (wallclock_slot, wallclock_epoch) = wallclock_now(w);
    Converted {
        name: Name::BeaconApiEthV1EventsVoluntaryExitV2,
        data: Data::EthV1EventsVoluntaryExitV2(ev1::EventVoluntaryExitV2 {
            signature: hex0x(&e.signature.serialize()),
            message: Some(ev1::EventVoluntaryExitMessageV2 {
                epoch: u64v(epoch),
                validator_index: u64v(e.message.validator_index),
            }),
        }),
        extra: Some(AdditionalData::EthV1EventsVoluntaryExitV2(
            AdditionalEthV1EventsVoluntaryExitV2Data {
                epoch: Some(w.epoch_v2(epoch)),
                wallclock_slot: Some(wallclock_slot),
                wallclock_epoch: Some(wallclock_epoch),
            },
        )),
    }
}

pub(crate) fn contribution_and_proof(
    w: &Wallclock,
    now: SystemTime,
    c: &SignedContributionAndProof<Spec>,
) -> Converted {
    let contribution = &c.message.contribution;
    let slot = contribution.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsContributionAndProofV2,
        data: Data::EthV1EventsContributionAndProofV2(ev1::EventContributionAndProofV2 {
            signature: trimmed(hex0x(&c.signature.serialize())),
            message: Some(ev1::ContributionAndProofV2 {
                aggregator_index: u64v(c.message.aggregator_index),
                selection_proof: trimmed(hex0x(&c.message.selection_proof.serialize())),
                contribution: Some(ev1::SyncCommitteeContributionV2 {
                    slot: u64v(slot),
                    subcommittee_index: u64v(contribution.subcommittee_index),
                    aggregation_bits: prefixed_or_empty(&contribution.aggregation_bits.as_ssz_bytes()),
                    signature: trimmed(hex0x(&contribution.signature.serialize())),
                    beacon_block_root: root(&contribution.beacon_block_root),
                }),
            }),
        }),
        extra: Some(AdditionalData::EthV1EventsContributionAndProofV2(
            AdditionalEthV1EventsContributionAndProofV2Data {
                contribution: Some(AdditionalEthV1EventsContributionAndProofContributionV2Data {
                    slot: Some(w.slot_v2(slot, true)),
                    epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                    propagation: Some(w.propagation(now, slot)),
                }),
            },
        )),
    }
}

pub(crate) fn blob_sidecar(w: &Wallclock, now: SystemTime, b: &SseBlobSidecar) -> Converted {
    let slot = b.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsBlobSidecar,
        data: Data::EthV1EventsBlobSidecar(ev1::EventBlobSidecar {
            block_root: root(&b.block_root),
            slot: u64v(slot),
            index: u64v(b.index),
            kzg_commitment: hex0x(&b.kzg_commitment.0),
            versioned_hash: root(&b.versioned_hash),
        }),
        extra: Some(AdditionalData::EthV1EventsBlobSidecar(
            AdditionalEthV1EventsBlobSidecarData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    }
}

pub(crate) fn execution_payload(w: &Wallclock, now: SystemTime, e: &SseExecutionPayload) -> Converted {
    let slot = e.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsExecutionPayload,
        data: Data::EthV1EventsExecutionPayload(ev1::ExecutionPayloadEvent {
            slot: u64v(slot),
            builder_index: u64v(e.builder_index),
            block_hash: hex0x(e.block_hash.into_root().as_slice()),
            block_root: root(&e.block_root),
            execution_optimistic: e.execution_optimistic,
        }),
        extra: Some(AdditionalData::EthV1EventsExecutionPayload(
            AdditionalEthV1EventsExecutionPayloadData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    }
}

pub(crate) fn execution_payload_gossip(
    w: &Wallclock,
    now: SystemTime,
    e: &SseExecutionPayloadGossip,
) -> Converted {
    let slot = e.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsExecutionPayloadGossip,
        data: Data::EthV1EventsExecutionPayloadGossip(ev1::ExecutionPayloadEvent {
            slot: u64v(slot),
            builder_index: u64v(e.builder_index),
            block_hash: hex0x(e.block_hash.into_root().as_slice()),
            block_root: root(&e.block_root),
            execution_optimistic: false,
        }),
        extra: Some(AdditionalData::EthV1EventsExecutionPayloadGossip(
            AdditionalEthV1EventsExecutionPayloadGossipData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    }
}

pub(crate) fn execution_payload_available(
    w: &Wallclock,
    now: SystemTime,
    e: &SseExecutionPayloadAvailable,
) -> Converted {
    let slot = e.slot.as_u64();
    Converted {
        name: Name::BeaconApiEthV1EventsExecutionPayloadAvailable,
        data: Data::EthV1EventsExecutionPayloadAvailable(ev1::ExecutionPayloadAvailable {
            block_root: root(&e.block_root),
            slot: u64v(slot),
        }),
        extra: Some(AdditionalData::EthV1EventsExecutionPayloadAvailable(
            AdditionalEthV1EventsExecutionPayloadAvailableData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    }
}

fn quoted_u64<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        S(String),
        N(u64),
    }
    match Raw::deserialize(d)? {
        Raw::S(s) => s.parse().map_err(serde::de::Error::custom),
        Raw::N(n) => Ok(n),
    }
}

fn opt_quoted_u64<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    #[derive(Deserialize)]
    struct W(#[serde(deserialize_with = "quoted_u64")] u64);
    Ok(Option::<W>::deserialize(d)?.map(|w| w.0))
}

// A missing `epoch` is derived from the slot; Lighthouse's `SseChainReorg` requires it.
#[derive(Debug, Deserialize)]
pub(crate) struct ChainReorg {
    #[serde(deserialize_with = "quoted_u64")]
    pub(crate) slot: u64,
    #[serde(deserialize_with = "quoted_u64")]
    pub(crate) depth: u64,
    pub(crate) old_head_block: Hash256,
    pub(crate) old_head_state: Hash256,
    pub(crate) new_head_block: Hash256,
    pub(crate) new_head_state: Hash256,
    #[serde(default, deserialize_with = "opt_quoted_u64")]
    pub(crate) epoch: Option<u64>,
    #[serde(default)]
    pub(crate) execution_optimistic: bool,
}

impl ChainReorg {
    pub(crate) fn to_proto(&self, w: Option<&Wallclock>) -> ev1::EventChainReorgV2 {
        let epoch = match self.epoch.unwrap_or_default() {
            0 => w.map_or(0, |w| w.epoch_of_slot(self.slot)),
            e => e,
        };
        ev1::EventChainReorgV2 {
            slot: u64v(self.slot),
            depth: u64v(self.depth),
            old_head_block: root(&self.old_head_block),
            new_head_block: root(&self.new_head_block),
            old_head_state: root(&self.old_head_state),
            new_head_state: root(&self.new_head_state),
            epoch: u64v(epoch),
            execution_optimistic: self.execution_optimistic,
        }
    }

    pub(crate) fn to_proto_raw(&self) -> ev1::EventChainReorgV2 {
        let mut p = self.to_proto(None);
        p.epoch = u64v(self.epoch.unwrap_or_default());
        p
    }
}

pub(crate) fn chain_reorg(w: &Wallclock, now: SystemTime, r: &ChainReorg) -> Converted {
    Converted {
        name: Name::BeaconApiEthV1EventsChainReorgV2,
        data: Data::EthV1EventsChainReorgV2(r.to_proto(Some(w))),
        extra: Some(AdditionalData::EthV1EventsChainReorgV2(
            AdditionalEthV1EventsChainReorgV2Data {
                slot: Some(w.slot_v2(r.slot, false)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(r.slot))),
                propagation: Some(w.propagation(now, r.slot)),
            },
        )),
    }
}

// Lighthouse's `SseDataColumnSidecar` drops the optional `kzg_commitments`, which the event counts.
#[derive(Debug, Deserialize)]
pub(crate) struct DataColumnSidecar {
    pub(crate) block_root: Hash256,
    #[serde(deserialize_with = "quoted_u64")]
    pub(crate) index: u64,
    #[serde(deserialize_with = "quoted_u64")]
    pub(crate) slot: u64,
    #[serde(default)]
    pub(crate) kzg_commitments: Vec<serde::de::IgnoredAny>,
}

pub(crate) fn data_column_sidecar(w: &Wallclock, now: SystemTime, d: &DataColumnSidecar) -> Converted {
    Converted {
        name: Name::BeaconApiEthV1EventsDataColumnSidecar,
        data: Data::EthV1EventsDataColumnSidecar(ev1::EventDataColumnSidecar {
            slot: u64v(d.slot),
            index: u64v(d.index),
            block_root: root(&d.block_root),
            kzg_commitments_count: Some(UInt32Value {
                value: d.kzg_commitments.len() as u32,
            }),
            ..Default::default()
        }),
        extra: Some(AdditionalData::EthV1EventsDataColumnSidecar(
            AdditionalEthV1EventsDataColumnSidecarData {
                slot: Some(w.slot_v2(d.slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(d.slot))),
                propagation: Some(w.propagation(now, d.slot)),
            },
        )),
    }
}

// `current_slot` is optional (beacon-APIs #616) and Lighthouse's `SseFastConfirmation` requires it.
#[derive(Debug, Deserialize)]
pub(crate) struct FastConfirmation {
    pub(crate) block: Hash256,
    #[serde(deserialize_with = "quoted_u64")]
    pub(crate) slot: u64,
    #[serde(default, deserialize_with = "opt_quoted_u64")]
    pub(crate) current_slot: Option<u64>,
}

impl FastConfirmation {
    pub(crate) fn dedup_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        (self.slot, self.block).hash(&mut h);
        h.finish()
    }
}

pub(crate) fn fast_confirmation(w: &Wallclock, now: SystemTime, f: &FastConfirmation) -> Converted {
    let (wallclock_slot, wallclock_epoch) = wallclock_now(w);
    Converted {
        name: Name::BeaconApiEthV1EventsFastConfirmation,
        data: Data::EthV1EventsFastConfirmation(ev1::EventFastConfirmation {
            slot: u64v(f.slot),
            block: root(&f.block),
            current_slot: f.current_slot.and_then(u64v),
        }),
        extra: Some(AdditionalData::EthV1EventsFastConfirmation(
            AdditionalEthV1EventsFastConfirmationData {
                slot: Some(w.slot_v2(f.slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(f.slot))),
                propagation: Some(w.propagation(now, f.slot)),
                wallclock_slot: Some(wallclock_slot),
                wallclock_epoch: Some(wallclock_epoch),
            },
        )),
    }
}

// Accepts both the versioned wrapper and a bare object (Prysm) and keeps `payload_status` as the raw
// string.
#[derive(Debug, Deserialize)]
pub(crate) struct HeadV2 {
    #[serde(deserialize_with = "quoted_u64")]
    pub(crate) slot: u64,
    pub(crate) block: Hash256,
    pub(crate) state: Hash256,
    #[serde(default)]
    pub(crate) payload_status: String,
    #[serde(default)]
    pub(crate) epoch_transition: bool,
    pub(crate) current_epoch_dependent_root: Hash256,
    pub(crate) next_epoch_dependent_root: Hash256,
    #[serde(default)]
    pub(crate) execution_optimistic: bool,
}

// SSE payloads are wrapped as `{"version":..,"data":..}` by Lighthouse and bare by Prysm.
pub(crate) fn versioned<T: DeserializeOwned>(raw: &str) -> serde_json::Result<T> {
    #[derive(Deserialize)]
    struct Wrapper {
        #[serde(default)]
        version: String,
        data: Option<Box<serde_json::value::RawValue>>,
    }
    if let Ok(w) = serde_json::from_str::<Wrapper>(raw)
        && !w.version.is_empty()
        && let Some(data) = w.data
    {
        return serde_json::from_str(data.get());
    }
    serde_json::from_str(raw)
}

impl HeadV2 {
    pub(crate) fn parse(raw: &str) -> serde_json::Result<Self> {
        versioned(raw)
    }
}

pub(crate) fn head_v2(w: &Wallclock, now: SystemTime, h: &HeadV2) -> Converted {
    Converted {
        name: Name::BeaconApiEthV1EventsHeadV3,
        data: Data::EthV1EventsHeadV3(ev1::EventHeadV3 {
            slot: u64v(h.slot),
            block: root(&h.block),
            state: root(&h.state),
            payload_status: h.payload_status.clone(),
            epoch_transition: h.epoch_transition,
            current_epoch_dependent_root: root(&h.current_epoch_dependent_root),
            next_epoch_dependent_root: root(&h.next_epoch_dependent_root),
            execution_optimistic: h.execution_optimistic,
        }),
        extra: Some(AdditionalData::EthV1EventsHeadV3(
            AdditionalEthV1EventsHeadV3Data {
                slot: Some(w.slot_v2(h.slot, false)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(h.slot))),
                propagation: Some(w.propagation(now, h.slot)),
            },
        )),
    }
}

/// A message with its BLS signature before PQ or its XMSS signature from PQ on.
#[derive(Debug, Deserialize)]
pub(crate) struct Signed<T> {
    pub(crate) message: T,
    signature: String,
}

/// A payload attestation message with its BLS signature before PQ or its XMSS signature from PQ on.
#[derive(Debug, Deserialize)]
pub(crate) struct PayloadAttestationMessage {
    #[serde(deserialize_with = "quoted_u64")]
    validator_index: u64,
    data: PayloadAttestationData,
    signature: String,
}

fn bls_or_xmss_signature(signature: &str) -> anyhow::Result<String> {
    signature_hex(signature, &[BLS_SIGNATURE_LEN, XMSS_SIGNATURE_LEN])
}

pub(crate) fn execution_payload_bid(
    w: &Wallclock,
    now: SystemTime,
    b: &Signed<ExecutionPayloadBid<Spec>>,
) -> anyhow::Result<Converted> {
    let slot = b.message.slot.as_u64();
    Ok(Converted {
        name: Name::BeaconApiEthV1EventsExecutionPayloadBid,
        data: Data::EthV1EventsExecutionPayloadBid(block::bid(
            &b.message,
            bls_or_xmss_signature(&b.signature)?,
        )),
        extra: Some(AdditionalData::EthV1EventsExecutionPayloadBid(
            AdditionalEthV1EventsExecutionPayloadBidData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    })
}

pub(crate) fn payload_attestation(
    w: &Wallclock,
    now: SystemTime,
    m: &PayloadAttestationMessage,
) -> anyhow::Result<Converted> {
    let slot = m.data.slot.as_u64();
    Ok(Converted {
        name: Name::BeaconApiEthV1EventsPayloadAttestation,
        data: Data::EthV1EventsPayloadAttestation(ev1::PayloadAttestationMessage {
            validator_index: u64v(m.validator_index),
            data: block::payload_attestation_data(&m.data),
            signature: bls_or_xmss_signature(&m.signature)?,
        }),
        extra: Some(AdditionalData::EthV1EventsPayloadAttestation(
            AdditionalEthV1EventsPayloadAttestationData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    })
}

pub(crate) fn proposer_preferences(
    w: &Wallclock,
    now: SystemTime,
    p: &Signed<ProposerPreferences>,
) -> anyhow::Result<Converted> {
    let m = &p.message;
    let slot = m.proposal_slot.as_u64();
    Ok(Converted {
        name: Name::BeaconApiEthV1EventsProposerPreferences,
        data: Data::EthV1EventsProposerPreferences(ev1::SignedProposerPreferences {
            message: Some(ev1::ProposerPreferences {
                proposal_slot: u64v(slot),
                validator_index: u64v(m.validator_index),
                fee_recipient: m.fee_recipient.to_checksum(None),
                target_gas_limit: u64v(m.target_gas_limit),
                dependent_root: root(&m.dependent_root),
            }),
            signature: bls_or_xmss_signature(&p.signature)?,
        }),
        extra: Some(AdditionalData::EthV1EventsProposerPreferences(
            AdditionalEthV1EventsProposerPreferencesData {
                slot: Some(w.slot_v2(slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                propagation: Some(w.propagation(now, slot)),
            },
        )),
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::config::EthereumConfig;

    const ROOT: &str = "0x1111111111111111111111111111111111111111111111111111111111111111";

    fn data(slot: u64) -> String {
        format!(
            r#"{{"slot":"{slot}","index":"0","beacon_block_root":"{ROOT}","source":{{"epoch":"1","root":"{ROOT}"}},"target":{{"epoch":"2","root":"{ROOT}"}}}}"#
        )
    }

    fn sig() -> String {
        format!("0x{}", "ab".repeat(96))
    }

    fn beacon() -> std::sync::Arc<BeaconNode> {
        let cfg = EthereumConfig {
            beacon_node_address: "http://127.0.0.1:1".into(),
            ..Default::default()
        };
        BeaconNode::new(&cfg, false, false).unwrap().0
    }

    #[test]
    fn payload_attestations_keep_their_bls_or_xmss_signature() {
        let w = Wallclock::new(1000, Duration::from_secs(12), 32);
        let message = |version: &str, signature: &str| {
            let raw = format!(
                r#"{{"version":"{version}","data":{{"validator_index":"7","data":{{"beacon_block_root":"{ROOT}","slot":"9","payload_present":true,"blob_data_available":false}},"signature":"{signature}"}}}}"#
            );
            let m: PayloadAttestationMessage = versioned(&raw).unwrap();
            payload_attestation(&w, UNIX_EPOCH, &m).map(|c| match c.data {
                Data::EthV1EventsPayloadAttestation(p) => p.signature,
                other => panic!("{other:?}"),
            })
        };
        let xmss = format!("0x{}", "cd".repeat(2264));

        assert_eq!(message("gloas", &sig()).unwrap(), sig());
        assert_eq!(message("izar", &xmss).unwrap(), xmss);
        assert!(message("izar", "0xabcd").is_err());
    }

    #[test]
    fn execution_payload_bids_keep_their_xmss_signature() {
        let w = Wallclock::new(1000, Duration::from_secs(12), 32);
        let block: serde_json::Value = serde_json::from_str(include_str!(
            "../../ethereum/tests/fixtures/izar/signed_beacon_block.api.json"
        ))
        .unwrap();
        let mut bid = block["data"]["message"]["body"]["signed_execution_payload_bid"].clone();
        let xmss = format!("0x{}", "cd".repeat(2264));
        bid["signature"] = xmss.clone().into();
        let raw = serde_json::json!({"version": "izar", "data": bid}).to_string();

        let b: Signed<ExecutionPayloadBid<Spec>> = versioned(&raw).unwrap();
        let Data::EthV1EventsExecutionPayloadBid(got) =
            execution_payload_bid(&w, UNIX_EPOCH, &b).unwrap().data
        else {
            panic!()
        };

        assert_eq!(got.signature, xmss);
        assert_eq!(
            got.message.unwrap().block_hash,
            bid["message"]["block_hash"].as_str().unwrap()
        );
    }

    #[test]
    fn proposer_preferences_keep_their_xmss_signature() {
        let w = Wallclock::new(1000, Duration::from_secs(12), 32);
        let xmss = format!("0x{}", "cd".repeat(2264));
        let raw = format!(
            r#"{{"version":"izar","data":{{"message":{{"dependent_root":"{ROOT}","proposal_slot":"40","validator_index":"7","fee_recipient":"0x{}","target_gas_limit":"60000000"}},"signature":"{xmss}"}}}}"#,
            "11".repeat(20)
        );

        let p: Signed<ProposerPreferences> = versioned(&raw).unwrap();
        let Data::EthV1EventsProposerPreferences(p) = proposer_preferences(&w, UNIX_EPOCH, &p).unwrap().data
        else {
            panic!()
        };

        assert_eq!(p.signature, xmss);
        assert_eq!(p.message.unwrap().proposal_slot.unwrap().value, 40);
    }

    #[test]
    fn electra_and_phase0_attestations_format_aggregation_bits() {
        let w = Wallclock::new(1000, Duration::from_secs(12), 32);
        let now = UNIX_EPOCH + Duration::from_millis(1000 * 1000 + 70 * 12 * 1000 + 1500);
        let electra = format!(
            r#"{{"aggregation_bits":"0x0d","data":{},"signature":"{}","committee_bits":"0x0100000000000000"}}"#,
            data(70),
            sig()
        );
        let a: RawAttestation = serde_json::from_str(&electra).unwrap();
        assert!(!a.is_single());
        let c = attestation(&beacon(), &w, now, &a).unwrap();
        let Data::EthV1EventsAttestationV2(p) = c.data else {
            panic!()
        };
        assert_eq!(p.aggregation_bits, "0x0d");
        assert_eq!(p.signature, "");
        let Some(AdditionalData::EthV1EventsAttestationV2(extra)) = c.extra else {
            panic!()
        };
        assert_eq!(extra.epoch.unwrap().number.unwrap().value, 2);
        assert_eq!(extra.propagation.unwrap().slot_start_diff.unwrap().value, 1500);
        assert!(extra.attesting_validator.is_none());

        let phase0 = format!(
            r#"{{"aggregation_bits":"0x05","data":{},"signature":"{}"}}"#,
            data(70),
            sig()
        );
        let a: RawAttestation = serde_json::from_str(&phase0).unwrap();
        let c = attestation(&beacon(), &w, now, &a).unwrap();
        let Data::EthV1EventsAttestationV2(p) = c.data else {
            panic!()
        };
        assert_eq!(p.signature, "0xaba...babab");
    }

    #[test]
    fn pq_attestations_with_xmss_signatures_decode() {
        let w = Wallclock::new(1000, Duration::from_secs(12), 32);
        let now = UNIX_EPOCH + Duration::from_secs(1000 + 4070 * 12);
        let xmss = |byte: &str| format!("\"0x{}\"", byte.repeat(2264));
        let aggregate = format!(
            r#"{{"aggregation_bits":"0x0b","data":{},"signature":[{},{},{}],"committee_bits":"0x0200"}}"#,
            data(4070),
            xmss("ab"),
            xmss("cd"),
            xmss("ef")
        );
        let a: RawAttestation = serde_json::from_str(&aggregate).unwrap();
        let c = attestation(&beacon(), &w, now, &a).unwrap();
        let Data::EthV1EventsAttestationV2(p) = c.data else {
            panic!()
        };
        assert_eq!(p.aggregation_bits, "0x0b");
        assert_eq!(p.signature, "");
        assert_eq!(p.data.unwrap().slot.unwrap().value, 4070);

        let short = format!(
            r#"{{"aggregation_bits":"0x0b","data":{},"signature":["0x{}"],"committee_bits":"0x0200"}}"#,
            data(4070),
            "ab".repeat(2404)
        );
        let a: RawAttestation = serde_json::from_str(&short).unwrap();
        assert!(attestation(&beacon(), &w, now, &a).is_err());

        let unsigned_phase0 = format!(r#"{{"aggregation_bits":"0x05","data":{}}}"#, data(70));
        let a: RawAttestation = serde_json::from_str(&unsigned_phase0).unwrap();
        assert!(attestation(&beacon(), &w, now, &a).is_err());

        let single = format!(
            r#"{{"committee_index":"1","attester_index":"77","data":{},"signature":{}}}"#,
            data(4070),
            xmss("cd")
        );
        let a: RawAttestation = serde_json::from_str(&single).unwrap();
        let c = single_attestation(&w, now, &a).unwrap();
        let Some(AdditionalData::EthV1EventsAttestationV2(extra)) = c.extra else {
            panic!()
        };
        assert_eq!(extra.attesting_validator.unwrap().index.unwrap().value, 77);
    }

    #[test]
    fn a_reconfirmed_block_has_one_dedup_key() {
        let block = "0x1111111111111111111111111111111111111111111111111111111111111111";
        let at = |current: u64| {
            serde_json::from_str::<FastConfirmation>(&format!(
                r#"{{"block":"{block}","slot":"70","current_slot":"{current}"}}"#
            ))
            .unwrap()
            .dedup_key()
        };
        let other_slot = serde_json::from_str::<FastConfirmation>(&format!(
            r#"{{"block":"{block}","slot":"71","current_slot":"72"}}"#
        ))
        .unwrap()
        .dedup_key();
        assert_eq!(at(71), at(73));
        assert_ne!(at(71), other_slot);
    }

    #[test]
    fn the_same_attestation_on_both_topics_has_one_dedup_key() {
        let attestation_topic = format!(
            r#"{{"committee_index":"3","attester_index":"77","data":{},"signature":"{}"}}"#,
            data(70),
            sig()
        );
        let single_topic = format!(
            r#"{{"attester_index":"77","committee_index":3,"signature":"{}","data":{}}}"#,
            sig().to_ascii_uppercase().replacen("0X", "0x", 1),
            data(70)
        );
        let other = format!(
            r#"{{"committee_index":"3","attester_index":"78","data":{},"signature":"{}"}}"#,
            data(70),
            sig()
        );
        let key = |s: &str| serde_json::from_str::<RawAttestation>(s).unwrap().dedup_key();
        assert_eq!(key(&attestation_topic), key(&single_topic));
        assert_ne!(key(&attestation_topic), key(&other));
    }

    #[test]
    fn single_attestation_keeps_attester() {
        let w = Wallclock::new(1000, Duration::from_secs(12), 32);
        let raw = format!(
            r#"{{"committee_index":"3","attester_index":"77","data":{},"signature":"{}"}}"#,
            data(70),
            sig()
        );
        let a: RawAttestation = serde_json::from_str(&raw).unwrap();
        assert!(a.is_single());
        let c = single_attestation(&w, UNIX_EPOCH, &a).unwrap();
        let Some(AdditionalData::EthV1EventsAttestationV2(extra)) = c.extra else {
            panic!()
        };
        let v = extra.attesting_validator.unwrap();
        assert_eq!(
            (v.committee_index.unwrap().value, v.index.unwrap().value),
            (3, 77)
        );
        assert_eq!(
            extra.propagation.unwrap().slot_start_diff.unwrap().value,
            (-1_840_000i64) as u64
        );
    }
}
