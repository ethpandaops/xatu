//! Signed beacon blocks and execution payload envelopes of every fork xatu decodes: Lighthouse's
//! types up to Gloas, and [`heze`]'s from Heze.

use bls::Signature;
use ssz::{Decode, DecodeError};
use types::{
    AttestationRef, AttesterSlashingRef, BuilderDepositRequest, BuilderExitRequest, ChainSpec, Deposit,
    EthSpec, ExecutionPayloadGloas, ForkName, Graffiti, Hash256, ListRef, PayloadAttestation,
    ProposerSlashing, SignedBeaconBlock, SignedBlsToExecutionChange, SignedExecutionPayloadBidGloas,
    SignedExecutionPayloadEnvelope, SignedVoluntaryExit, Slot, SyncAggregate,
};
use xatu_proto::xatu::eth::v1 as ev1;

use crate::{
    beacon_block::{gloas_execution_requests, heze_execution_requests},
    heze::{self, BuilderPqRegistrationRequest, ValidatorPqRegistrationRequest},
};

#[derive(Debug, Clone, PartialEq)]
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
        if message_slot(bytes).is_ok_and(|slot| spec.fork_name_at_slot::<E>(slot).heze_enabled()) {
            return Self::heze_from_ssz_bytes(bytes);
        }
        SignedBeaconBlock::from_ssz_bytes(bytes, spec).map(Self::Lighthouse)
    }

    /// SSZ decode as the given fork.
    pub fn from_ssz_bytes_by_fork(bytes: &[u8], fork: ForkName) -> Result<Self, DecodeError> {
        if fork.heze_enabled() {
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

    pub fn signature(&self) -> &Signature {
        match self {
            Self::Lighthouse(b) => b.signature(),
            Self::Heze(b) => &b.signature,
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

    pub fn proposer_slashings(&self) -> &[ProposerSlashing] {
        match self {
            Self::Lighthouse(b) => b.message().body().proposer_slashings().as_slice(),
            Self::Heze(b) => &b.message.body.proposer_slashings,
        }
    }

    pub fn voluntary_exits(&self) -> &[SignedVoluntaryExit] {
        match self {
            Self::Lighthouse(b) => b.message().body().voluntary_exits().as_slice(),
            Self::Heze(b) => &b.message.body.voluntary_exits,
        }
    }

    /// The block's deposits. Heze blocks have none (EIP-8015).
    pub fn deposits(&self) -> &[Deposit] {
        match self {
            Self::Lighthouse(b) => b.message().body().deposits().as_slice(),
            Self::Heze(_) => &[],
        }
    }

    pub fn bls_to_execution_changes(&self) -> Option<&[SignedBlsToExecutionChange]> {
        match self {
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
    pub fn signed_execution_payload_bid(&self) -> Option<&SignedExecutionPayloadBidGloas<E>> {
        match self {
            Self::Lighthouse(SignedBeaconBlock::Gloas(b)) => {
                Some(&b.message.body.signed_execution_payload_bid)
            }
            Self::Lighthouse(_) => None,
            Self::Heze(b) => Some(&b.message.body.signed_execution_payload_bid),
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
pub enum SignedEnvelope<E: EthSpec> {
    Gloas(SignedExecutionPayloadEnvelope<E>),
    Heze(heze::SignedExecutionPayloadEnvelope<E>),
}

impl<E: EthSpec> SignedEnvelope<E> {
    /// SSZ decode as the given fork, which is Gloas or later.
    pub fn from_ssz_bytes_by_fork(bytes: &[u8], fork: ForkName) -> Result<Self, DecodeError> {
        if fork.heze_enabled() {
            heze::SignedExecutionPayloadEnvelope::from_ssz_bytes(bytes).map(Self::Heze)
        } else {
            SignedExecutionPayloadEnvelope::from_ssz_bytes(bytes).map(Self::Gloas)
        }
    }

    pub fn payload(&self) -> &ExecutionPayloadGloas<E> {
        match self {
            Self::Gloas(e) => &e.message.payload,
            Self::Heze(e) => &e.message.payload,
        }
    }

    pub fn beacon_block_root(&self) -> Hash256 {
        match self {
            Self::Gloas(e) => e.message.beacon_block_root,
            Self::Heze(e) => e.message.beacon_block_root,
        }
    }

    pub fn execution_requests(&self) -> ev1::ElectraExecutionRequests {
        match self {
            Self::Gloas(e) => gloas_execution_requests(&e.message.execution_requests),
            Self::Heze(e) => heze_execution_requests(&e.message.execution_requests),
        }
    }

    pub fn builder_deposits(&self) -> &[BuilderDepositRequest] {
        match self {
            Self::Gloas(e) => &e.message.execution_requests.builder_deposits,
            Self::Heze(e) => &e.message.execution_requests.builder_deposits,
        }
    }

    pub fn builder_exits(&self) -> &[BuilderExitRequest] {
        match self {
            Self::Gloas(e) => &e.message.execution_requests.builder_exits,
            Self::Heze(e) => &e.message.execution_requests.builder_exits,
        }
    }

    /// The EIP-8483 validator PQ registration requests, which only Heze envelopes carry.
    pub fn validator_pq_registrations(&self) -> &[ValidatorPqRegistrationRequest] {
        match self {
            Self::Gloas(_) => &[],
            Self::Heze(e) => &e.message.execution_requests.validator_pq_registrations,
        }
    }

    /// The EIP-8483 builder PQ registration requests, which only Heze envelopes carry.
    pub fn builder_pq_registrations(&self) -> &[BuilderPqRegistrationRequest] {
        match self {
            Self::Gloas(_) => &[],
            Self::Heze(e) => &e.message.execution_requests.builder_pq_registrations,
        }
    }
}
