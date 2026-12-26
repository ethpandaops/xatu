//! Signed beacon blocks and execution payload envelopes of every fork xatu decodes: Lighthouse's
//! types up to Gloas, and [`heze`]'s from Heze.

use bls::Signature;
use ssz::{Decode, DecodeError};
use types::{
    AttestationRef, AttesterSlashingRef, BuilderDepositRequest, BuilderExitRequest, ChainSpec, Deposit,
    EthSpec, ExecutionPayloadBid, ExecutionPayloadGloas, ForkName, Graffiti, Hash256, ListRef,
    PayloadAttestation, ProposerSlashing, SignedBeaconBlock, SignedBlsToExecutionChange,
    SignedExecutionPayloadBid, SignedExecutionPayloadEnvelopeGloas, SignedExecutionPayloadEnvelopeIzar,
    SignedVoluntaryExit, Slot, SyncAggregate,
};
use xatu_proto::xatu::eth::{v1 as ev1, v2 as ev2};

use crate::{
    beacon_block::{
        gloas_execution_requests, heze_execution_requests, pq_envelope_execution_requests,
        pq_execution_requests,
    },
    heze,
};

#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "PQ blocks carry their XMSS signature inline; blocks are decoded once and shared behind an Arc"
)]
pub enum SignedBlock<E: EthSpec> {
    Lighthouse(SignedBeaconBlock<E>),
    Heze(heze::SignedBeaconBlock<E>),
}

impl<E: EthSpec> From<SignedBeaconBlock<E>> for SignedBlock<E> {
    fn from(b: SignedBeaconBlock<E>) -> Self {
        Self::Lighthouse(b)
    }
}

fn message_slot(bytes: &[u8]) -> Result<Slot, DecodeError> {
    let mut builder = ssz::SszDecoderBuilder::new(bytes);
    builder.register_anonymous_variable_length_item()?;
    builder.register_type::<Signature>()?;
    let mut decoder = builder.build()?;
    let message = decoder.decode_next_with(|b| Ok(b.to_vec()))?;
    let len = <Slot as Decode>::ssz_fixed_len();
    Slot::from_ssz_bytes(message.get(..len).ok_or(DecodeError::InvalidByteLength {
        len: message.len(),
        expected: len,
    })?)
}

impl<E: EthSpec> SignedBlock<E> {
    /// SSZ decode, with the fork given by the block's slot.
    pub fn from_ssz_bytes(bytes: &[u8], spec: &ChainSpec) -> Result<Self, DecodeError> {
        if message_slot(bytes).is_ok_and(|slot| spec.fork_name_at_slot::<E>(slot) == ForkName::Heze) {
            return Self::heze_from_ssz_bytes(bytes);
        }
        SignedBeaconBlock::from_ssz_bytes(bytes, spec).map(Self::Lighthouse)
    }

    /// SSZ decode as the given fork.
    pub fn from_ssz_bytes_by_fork(bytes: &[u8], fork: ForkName) -> Result<Self, DecodeError> {
        if fork == ForkName::Heze {
            return Self::heze_from_ssz_bytes(bytes);
        }
        <SignedBeaconBlock<E> as types::ForkVersionDecode>::from_ssz_bytes_by_fork(bytes, fork)
            .map(Self::Lighthouse)
    }

    fn heze_from_ssz_bytes(bytes: &[u8]) -> Result<Self, DecodeError> {
        heze::SignedBeaconBlock::from_ssz_bytes(bytes).map(Self::Heze)
    }

    pub fn fork_name_unchecked(&self) -> ForkName {
        match self {
            Self::Lighthouse(b) => b.fork_name_unchecked(),
            Self::Heze(_) => ForkName::Heze,
        }
    }

    pub fn lighthouse(&self) -> Option<&SignedBeaconBlock<E>> {
        match self {
            Self::Lighthouse(b) => Some(b),
            Self::Heze(_) => None,
        }
    }

    pub fn slot(&self) -> Slot {
        match self {
            Self::Lighthouse(b) => b.slot(),
            Self::Heze(b) => b.message.slot,
        }
    }

    pub fn proposer_index(&self) -> u64 {
        match self {
            Self::Lighthouse(b) => b.message().proposer_index(),
            Self::Heze(b) => b.message.proposer_index,
        }
    }

    pub fn parent_root(&self) -> Hash256 {
        match self {
            Self::Lighthouse(b) => b.parent_root(),
            Self::Heze(b) => b.message.parent_root,
        }
    }

    /// The proposer's signature as its SSZ bytes: a BLS signature, or an XMSS signature for PQ blocks.
    pub fn signature_bytes(&self) -> Vec<u8> {
        match self {
            Self::Lighthouse(SignedBeaconBlock::Izar(b)) => b.signature.as_bytes().to_vec(),
            Self::Lighthouse(b) => b
                .signature()
                .map_or_else(|_| Vec::new(), |s| s.serialize().to_vec()),
            Self::Heze(b) => b.signature.serialize().to_vec(),
        }
    }

    pub fn graffiti(&self) -> &Graffiti {
        match self {
            Self::Lighthouse(b) => b.message().body().graffiti(),
            Self::Heze(b) => &b.message.body.graffiti,
        }
    }

    pub fn sync_aggregate(&self) -> Option<&SyncAggregate<E>> {
        match self {
            Self::Lighthouse(b) => b.message().body().sync_aggregate().ok(),
            Self::Heze(b) => Some(&b.message.body.sync_aggregate),
        }
    }

    pub fn attestations(&self) -> Vec<AttestationRef<'_, E>> {
        match self {
            Self::Lighthouse(b) => b.message().body().attestations().collect(),
            Self::Heze(b) => b
                .message
                .body
                .attestations
                .iter()
                .map(AttestationRef::Gloas)
                .collect(),
        }
    }

    pub fn attester_slashings(&self) -> Vec<AttesterSlashingRef<'_, E>> {
        match self {
            Self::Lighthouse(b) => b.message().body().attester_slashings().collect(),
            Self::Heze(b) => b
                .message
                .body
                .attester_slashings
                .iter()
                .map(AttesterSlashingRef::Gloas)
                .collect(),
        }
    }

    /// The block's BLS-signed proposer slashings. PQ blocks carry XMSS-signed ones instead and
    /// report none here.
    pub fn proposer_slashings(&self) -> &[ProposerSlashing] {
        match self {
            Self::Lighthouse(b) => b
                .message()
                .body()
                .proposer_slashings()
                .map_or(&[], ListRef::as_slice),
            Self::Heze(b) => &b.message.body.proposer_slashings,
        }
    }

    /// The block's voluntary exits. PQ blocks carry them as execution requests and report none here.
    pub fn voluntary_exits(&self) -> &[SignedVoluntaryExit] {
        match self {
            Self::Lighthouse(b) => b
                .message()
                .body()
                .voluntary_exits()
                .map_or(&[], ListRef::as_slice),
            Self::Heze(b) => &b.message.body.voluntary_exits,
        }
    }

    /// The block's deposits. Heze and PQ blocks have none (EIP-8015).
    pub fn deposits(&self) -> &[Deposit] {
        match self {
            Self::Lighthouse(b) => b.message().body().deposits(),
            Self::Heze(_) => &[],
        }
    }

    /// The block's BLS to execution changes, from Capella. PQ blocks have none (EIP-8530).
    pub fn bls_to_execution_changes(&self) -> Option<&[SignedBlsToExecutionChange]> {
        match self {
            Self::Lighthouse(SignedBeaconBlock::Izar(_)) => Some(&[]),
            Self::Lighthouse(b) => b
                .message()
                .body()
                .bls_to_execution_changes()
                .ok()
                .map(ListRef::as_slice),
            Self::Heze(b) => Some(&b.message.body.bls_to_execution_changes),
        }
    }

    /// The execution payload bid of a Gloas or Heze block.
    pub fn signed_execution_payload_bid(&self) -> Option<&SignedExecutionPayloadBid<E>> {
        match self {
            Self::Lighthouse(SignedBeaconBlock::Gloas(b)) => {
                Some(&b.message.body.signed_execution_payload_bid)
            }
            Self::Lighthouse(_) => None,
            Self::Heze(b) => Some(&b.message.body.signed_execution_payload_bid),
        }
    }

    /// The execution payload bid of a Gloas, PQ or Heze block.
    pub fn execution_payload_bid(&self) -> Option<&ExecutionPayloadBid<E>> {
        match self {
            Self::Lighthouse(SignedBeaconBlock::Izar(b)) => {
                Some(&b.message.body.signed_execution_payload_bid.message)
            }
            other => other.signed_execution_payload_bid().map(|b| &b.message),
        }
    }

    pub fn payload_attestations(&self) -> &[PayloadAttestation<E>] {
        match self {
            Self::Lighthouse(SignedBeaconBlock::Gloas(b)) => &b.message.body.payload_attestations,
            Self::Lighthouse(_) => &[],
            Self::Heze(b) => &b.message.body.payload_attestations,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "PQ envelopes carry their XMSS signature inline; envelopes are decoded once and shared behind an Arc"
)]
pub enum SignedEnvelope<E: EthSpec> {
    Gloas(SignedExecutionPayloadEnvelopeGloas<E>),
    Pq(SignedExecutionPayloadEnvelopeIzar<E>),
    Heze(heze::SignedExecutionPayloadEnvelope<E>),
}

impl<E: EthSpec> SignedEnvelope<E> {
    /// SSZ decode as the given fork, which is Gloas or later.
    pub fn from_ssz_bytes_by_fork(bytes: &[u8], fork: ForkName) -> Result<Self, DecodeError> {
        match fork {
            ForkName::Izar => SignedExecutionPayloadEnvelopeIzar::from_ssz_bytes(bytes).map(Self::Pq),
            ForkName::Heze => heze::SignedExecutionPayloadEnvelope::from_ssz_bytes(bytes).map(Self::Heze),
            _ => SignedExecutionPayloadEnvelopeGloas::from_ssz_bytes(bytes).map(Self::Gloas),
        }
    }

    pub fn payload(&self) -> &ExecutionPayloadGloas<E> {
        match self {
            Self::Gloas(e) => &e.message.payload,
            Self::Pq(e) => &e.message.payload,
            Self::Heze(e) => &e.message.payload,
        }
    }

    pub fn beacon_block_root(&self) -> Hash256 {
        match self {
            Self::Gloas(e) => e.message.beacon_block_root,
            Self::Pq(e) => e.message.beacon_block_root,
            Self::Heze(e) => e.message.beacon_block_root,
        }
    }

    /// The envelope's execution requests, including the EIP-8483 PQ registration requests that
    /// Heze and PQ envelopes carry.
    pub fn execution_requests(&self) -> ev1::ElectraExecutionRequests {
        match self {
            Self::Gloas(e) => gloas_execution_requests(&e.message.execution_requests),
            Self::Pq(e) => pq_envelope_execution_requests(&e.message.execution_requests),
            Self::Heze(e) => heze_execution_requests(&e.message.execution_requests),
        }
    }

    /// The execution requests of a PQ envelope with its voluntary exits (EIP-8531), which earlier envelopes cannot carry.
    pub fn pq_execution_requests(&self) -> Option<ev2::ExecutionRequestsPq> {
        match self {
            Self::Pq(e) => Some(pq_execution_requests(&e.message.execution_requests)),
            Self::Gloas(_) | Self::Heze(_) => None,
        }
    }

    pub fn builder_deposits(&self) -> &[BuilderDepositRequest] {
        match self {
            Self::Gloas(e) => &e.message.execution_requests.builder_deposits,
            Self::Pq(e) => &e.message.execution_requests.builder_deposits,
            Self::Heze(e) => &e.message.execution_requests.builder_deposits,
        }
    }

    pub fn builder_exits(&self) -> &[BuilderExitRequest] {
        match self {
            Self::Gloas(e) => &e.message.execution_requests.builder_exits,
            Self::Pq(e) => &e.message.execution_requests.builder_exits,
            Self::Heze(e) => &e.message.execution_requests.builder_exits,
        }
    }
}

#[cfg(test)]
mod tests {
    use ssz::{Decode, Encode};
    use tree_hash::TreeHash;
    use types::{MainnetEthSpec, SignedBeaconBlockIzar, SignedExecutionPayloadEnvelopeIzar};

    fn fixture(name: &str) -> (Vec<u8>, serde_json::Value, serde_json::Value) {
        let read = |extension: &str| {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/izar");
            std::fs::read(format!("{dir}/{name}.{extension}")).unwrap()
        };
        (
            snap::raw::Decoder::new()
                .decompress_vec(&read("ssz_snappy"))
                .unwrap(),
            crate::beacon::versioned_body(&read("api.json")).unwrap()["data"].take(),
            serde_json::from_slice(&read("roots.json")).unwrap(),
        )
    }

    fn root_hex(value: &impl TreeHash) -> String {
        format!("{:#x}", value.tree_hash_root())
    }

    #[test]
    fn izar_blocks_decode_reencode_and_hash_like_the_spec() {
        let (bytes, json, roots) = fixture("signed_beacon_block");
        let block = SignedBeaconBlockIzar::<MainnetEthSpec>::from_ssz_bytes(&bytes).unwrap();
        assert_eq!(block.as_ssz_bytes(), bytes);
        assert_eq!(
            serde_json::from_value::<SignedBeaconBlockIzar<MainnetEthSpec>>(json).unwrap(),
            block
        );
        let body = &block.message.body;
        assert_eq!(root_hex(&block.message), roots["block"]);
        assert_eq!(root_hex(body), roots["body"]);
        assert_eq!(
            root_hex(&body.parent_execution_requests),
            roots["parent_execution_requests"]
        );
    }

    #[test]
    fn izar_envelopes_decode_reencode_and_hash_like_the_spec() {
        let (bytes, json, roots) = fixture("signed_execution_payload_envelope");
        let envelope = SignedExecutionPayloadEnvelopeIzar::<MainnetEthSpec>::from_ssz_bytes(&bytes).unwrap();
        assert_eq!(envelope.as_ssz_bytes(), bytes);
        assert_eq!(
            serde_json::from_value::<SignedExecutionPayloadEnvelopeIzar<MainnetEthSpec>>(json).unwrap(),
            envelope
        );
        assert_eq!(root_hex(&envelope.message), roots["message"]);
        assert_eq!(
            root_hex(&envelope.message.execution_requests),
            roots["execution_requests"]
        );
    }
}
