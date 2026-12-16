//! Heze containers as consensus-specs v1.7.0-beta.6 defines them.
//!
//! Lighthouse's `Heze` variants follow an earlier draft (with FOCIL, `eth1_data` and `deposits`), so
//! the containers Heze modifies are defined here over Lighthouse's Gloas field types. Heze changes
//! `BeaconBlockBody` (EIP-8015 removes `eth1_data` and `deposits`), `ExecutionRequests` (EIP-8483
//! adds the PQ registration requests) and `BeaconState`; every other container is Gloas's. The
//! Lighthouse build xatu links holds PQ registry entries in its `Validator` and `Builder`, so the
//! Gloas versions of those two are defined here as well.

use bls::{PublicKeyBytes, Signature};
use milhouse::{List, ProgressiveList, Vector};
use serde::{Deserialize, Serialize};
use ssz_derive::{Decode, Encode};
use ssz_types::{
    BitVector, FixedVector, ProgressiveVariableList,
    typenum::{U36, U72, U1024},
};
use tree_hash_derive::TreeHash;
use types::{
    Address, AttestationGloas, AttesterSlashingGloas, BeaconBlockHeader, BuilderDepositRequest,
    BuilderExitRequest, BuilderPendingPayment, BuilderPendingWithdrawal, Checkpoint, ConsolidationRequest,
    DepositRequest, Epoch, EthSpec, ExecutionBlockHash, ExecutionPayloadBidGloas, ExecutionPayloadGloas,
    Fork, Graffiti, Hash256, HistoricalSummary, ParticipationFlags, PayloadAttestation, PendingConsolidation,
    PendingDeposit, PendingPartialWithdrawal, ProposerSlashingBase, SignedBlsToExecutionChange,
    SignedExecutionPayloadBidGloas, SignedVoluntaryExit, Slot, SyncAggregate, SyncCommittee, Withdrawal,
    WithdrawalRequest,
};

/// `MAX_VALIDATOR_PQ_REGISTRATION_REQUESTS_PER_PAYLOAD` and
/// `MAX_BUILDER_PQ_REGISTRATION_REQUESTS_PER_PAYLOAD`.
pub type MaxPqRegistrationRequestsPerPayload = U1024;

/// EIP-8483 validator PQ registration request, execution request type `0x05`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode, TreeHash)]
pub struct ValidatorPqRegistrationRequest {
    pub source_address: Address,
    pub validator_pubkey: PublicKeyBytes,
    #[serde(with = "ssz_types::serde_utils::hex_fixed_vec")]
    pub pq_data: FixedVector<u8, U72>,
}

/// EIP-8483 builder PQ registration request, execution request type `0x06`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode, TreeHash)]
pub struct BuilderPqRegistrationRequest {
    pub source_address: Address,
    pub builder_pubkey: PublicKeyBytes,
    #[serde(with = "ssz_types::serde_utils::hex_fixed_vec")]
    pub pq_data: FixedVector<u8, U36>,
}

/// The Gloas validator registry entry, with a BLS public key.
#[derive(Debug, Clone, PartialEq, Encode, Decode, TreeHash)]
pub struct Validator {
    pub pubkey: PublicKeyBytes,
    pub withdrawal_credentials: Hash256,
    pub effective_balance: u64,
    pub slashed: bool,
    pub activation_eligibility_epoch: Epoch,
    pub activation_epoch: Epoch,
    pub exit_epoch: Epoch,
    pub withdrawable_epoch: Epoch,
}

/// The Gloas builder registry entry, with a BLS public key.
#[derive(Debug, Clone, PartialEq, Encode, Decode, TreeHash)]
pub struct Builder {
    pub pubkey: PublicKeyBytes,
    pub version: u8,
    pub execution_address: Address,
    pub balance: u64,
    pub deposit_epoch: Epoch,
    pub withdrawable_epoch: Epoch,
}

/// A validator's registered PQ material in the beacon state.
#[derive(Debug, Clone, PartialEq, Encode, Decode, TreeHash)]
pub struct ValidatorPqRegistration {
    pub validator_index: u64,
    pub pq_data: FixedVector<u8, U72>,
}

/// A builder's registered PQ material in the beacon state.
#[derive(Debug, Clone, PartialEq, Encode, Decode, TreeHash)]
pub struct BuilderPqRegistration {
    pub builder_pubkey: PublicKeyBytes,
    pub pq_data: FixedVector<u8, U36>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, Encode, Decode, TreeHash)]
#[serde(bound = "E: EthSpec")]
#[tree_hash(
    struct_behaviour = "progressive_container",
    active_fields(1, 1, 1, 1, 1, 1, 1)
)]
pub struct ExecutionRequests<E: EthSpec> {
    pub deposits: ProgressiveVariableList<DepositRequest>,
    pub withdrawals: ProgressiveVariableList<WithdrawalRequest, E::MaxWithdrawalRequestsPerPayload>,
    pub consolidations: ProgressiveVariableList<ConsolidationRequest, E::MaxConsolidationRequestsPerPayload>,
    pub builder_deposits:
        ProgressiveVariableList<BuilderDepositRequest, E::MaxBuilderDepositRequestsPerPayload>,
    pub builder_exits: ProgressiveVariableList<BuilderExitRequest, E::MaxBuilderExitRequestsPerPayload>,
    pub validator_pq_registrations:
        ProgressiveVariableList<ValidatorPqRegistrationRequest, MaxPqRegistrationRequestsPerPayload>,
    pub builder_pq_registrations:
        ProgressiveVariableList<BuilderPqRegistrationRequest, MaxPqRegistrationRequestsPerPayload>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode, TreeHash)]
#[serde(bound = "E: EthSpec")]
#[tree_hash(
    struct_behaviour = "progressive_container",
    active_fields(1, 0, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1)
)]
pub struct BeaconBlockBody<E: EthSpec> {
    pub randao_reveal: Signature,
    pub graffiti: Graffiti,
    pub proposer_slashings: ProgressiveVariableList<ProposerSlashingBase, E::MaxProposerSlashings>,
    pub attester_slashings: ProgressiveVariableList<AttesterSlashingGloas<E>, E::MaxAttesterSlashingsElectra>,
    pub attestations: ProgressiveVariableList<AttestationGloas<E>, E::MaxAttestationsElectra>,
    pub voluntary_exits: ProgressiveVariableList<SignedVoluntaryExit, E::MaxVoluntaryExits>,
    pub sync_aggregate: SyncAggregate<E>,
    pub bls_to_execution_changes:
        ProgressiveVariableList<SignedBlsToExecutionChange, E::MaxBlsToExecutionChanges>,
    pub signed_execution_payload_bid: SignedExecutionPayloadBidGloas<E>,
    pub payload_attestations: ProgressiveVariableList<PayloadAttestation<E>, E::MaxPayloadAttestations>,
    pub parent_execution_requests: ExecutionRequests<E>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode, TreeHash)]
#[serde(bound = "E: EthSpec")]
pub struct BeaconBlock<E: EthSpec> {
    pub slot: Slot,
    #[serde(with = "serde_utils::quoted_u64")]
    pub proposer_index: u64,
    pub parent_root: Hash256,
    pub state_root: Hash256,
    pub body: BeaconBlockBody<E>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode, TreeHash)]
#[serde(bound = "E: EthSpec")]
pub struct SignedBeaconBlock<E: EthSpec> {
    pub message: BeaconBlock<E>,
    pub signature: Signature,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode, TreeHash)]
#[serde(bound = "E: EthSpec")]
#[tree_hash(struct_behaviour = "progressive_container", active_fields(1, 1, 1, 1, 1))]
pub struct ExecutionPayloadEnvelope<E: EthSpec> {
    pub payload: ExecutionPayloadGloas<E>,
    pub execution_requests: ExecutionRequests<E>,
    #[serde(with = "serde_utils::quoted_u64")]
    pub builder_index: u64,
    pub beacon_block_root: Hash256,
    pub parent_beacon_block_root: Hash256,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Encode, Decode, TreeHash)]
#[serde(bound = "E: EthSpec")]
pub struct SignedExecutionPayloadEnvelope<E: EthSpec> {
    pub message: ExecutionPayloadEnvelope<E>,
    pub signature: Signature,
}

#[derive(Debug, Clone, PartialEq, Encode, Decode, TreeHash)]
#[tree_hash(
    struct_behaviour = "progressive_container",
    active_fields(
        1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 1, 1, 1, 1, 1,
        1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1
    )
)]
pub struct BeaconState<E: EthSpec> {
    pub genesis_time: u64,
    pub genesis_validators_root: Hash256,
    pub slot: Slot,
    pub fork: Fork,
    pub latest_block_header: BeaconBlockHeader,
    pub block_roots: Vector<Hash256, E::SlotsPerHistoricalRoot>,
    pub state_roots: Vector<Hash256, E::SlotsPerHistoricalRoot>,
    pub historical_roots: List<Hash256, E::HistoricalRootsLimit>,
    pub validators: ProgressiveList<Validator>,
    pub balances: ProgressiveList<u64>,
    pub randao_mixes: Vector<Hash256, E::EpochsPerHistoricalVector>,
    pub slashings: Vector<u64, E::EpochsPerSlashingsVector>,
    pub previous_epoch_participation: ProgressiveList<ParticipationFlags>,
    pub current_epoch_participation: ProgressiveList<ParticipationFlags>,
    pub justification_bits: BitVector<E::JustificationBitsLength>,
    pub previous_justified_checkpoint: Checkpoint,
    pub current_justified_checkpoint: Checkpoint,
    pub finalized_checkpoint: Checkpoint,
    pub inactivity_scores: ProgressiveList<u64>,
    pub current_sync_committee: SyncCommittee<E>,
    pub next_sync_committee: SyncCommittee<E>,
    pub latest_block_hash: ExecutionBlockHash,
    pub next_withdrawal_index: u64,
    pub next_withdrawal_validator_index: u64,
    pub historical_summaries: List<HistoricalSummary, E::HistoricalRootsLimit>,
    pub deposit_balance_to_consume: u64,
    pub exit_balance_to_consume: u64,
    pub earliest_exit_epoch: Epoch,
    pub consolidation_balance_to_consume: u64,
    pub earliest_consolidation_epoch: Epoch,
    pub pending_deposits: ProgressiveList<PendingDeposit>,
    pub pending_partial_withdrawals: ProgressiveList<PendingPartialWithdrawal>,
    pub pending_consolidations: ProgressiveList<PendingConsolidation>,
    pub proposer_lookahead: Vector<u64, E::ProposerLookaheadSlots>,
    pub builders: ProgressiveList<Builder>,
    pub next_withdrawal_builder_index: u64,
    pub execution_payload_availability: BitVector<E::SlotsPerHistoricalRoot>,
    pub builder_pending_payments: Vector<BuilderPendingPayment, E::BuilderPendingPaymentsLimit>,
    pub builder_pending_withdrawals: ProgressiveList<BuilderPendingWithdrawal>,
    pub latest_execution_payload_bid: ExecutionPayloadBidGloas<E>,
    pub payload_expected_withdrawals: ProgressiveList<Withdrawal>,
    pub ptc_window: Vector<FixedVector<u64, E::PTCSize>, E::PtcWindowLength>,
    pub validator_pq_registrations: ProgressiveList<ValidatorPqRegistration>,
    pub builder_pq_registrations: ProgressiveList<BuilderPqRegistration>,
}

#[cfg(test)]
mod tests;
