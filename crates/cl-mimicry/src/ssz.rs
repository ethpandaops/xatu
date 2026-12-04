//! Gossip message containers as Hermes decodes them (Prysm v7 mainnet SSZ schemas).
//!
//! BLS signatures are kept as raw bytes: Hermes does not verify them, while Lighthouse's
//! signature types decompress the curve point on decode.

use ssz::ProgressiveBitList;
use ssz_derive::{Decode, Encode};
use ssz_types::{
    BitList, BitVector, FixedVector, ProgressiveVariableList, VariableList,
    typenum::{U1, U2, U4, U8, U16, U17, U20, U32, U64, U96, U128, U256, U512, U2048, U4096, U8192, U131072},
};
use tree_hash::TreeHash as _;
use tree_hash_derive::TreeHash;
use types::{
    AttestationData, BeaconBlockHeader, BlsToExecutionChange, ConsolidationRequest, Deposit, DepositRequest,
    Eth1Data, ExecutionPayloadBellatrix, ExecutionPayloadCapella, ExecutionPayloadDeneb,
    ExecutionPayloadElectra, ExecutionPayloadFulu, ExecutionRequestsElectra, Hash256, KzgCommitment,
    KzgProof, MainnetEthSpec, VoluntaryExit, Withdrawal, WithdrawalRequest,
};

type E = MainnetEthSpec;
pub type Sig = FixedVector<u8, U96>;
pub type Bytes20 = FixedVector<u8, U20>;
type U1073741824 = ssz_types::typenum::U1073741824;
type U1048576 = ssz_types::typenum::U1048576;

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedBeaconBlockHeader {
    pub message: BeaconBlockHeader,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct ProposerSlashing {
    pub signed_header_1: SignedBeaconBlockHeader,
    pub signed_header_2: SignedBeaconBlockHeader,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct IndexedAttestationBase {
    pub attesting_indices: VariableList<u64, U2048>,
    pub data: AttestationData,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct IndexedAttestationElectra {
    pub attesting_indices: VariableList<u64, U131072>,
    pub data: AttestationData,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AttesterSlashingBase {
    pub attestation_1: IndexedAttestationBase,
    pub attestation_2: IndexedAttestationBase,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AttesterSlashingElectra {
    pub attestation_1: IndexedAttestationElectra,
    pub attestation_2: IndexedAttestationElectra,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AttestationBase {
    pub aggregation_bits: BitList<U2048>,
    pub data: AttestationData,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AttestationElectra {
    pub aggregation_bits: BitList<U131072>,
    pub data: AttestationData,
    pub signature: Sig,
    pub committee_bits: BitVector<U64>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SingleAttestation {
    pub committee_id: u64,
    pub attester_index: u64,
    pub data: AttestationData,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedVoluntaryExit {
    pub message: VoluntaryExit,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SyncAggregate {
    pub sync_committee_bits: BitVector<U512>,
    pub sync_committee_signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedBlsToExecutionChange {
    pub message: BlsToExecutionChange,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BodyPhase0 {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: VariableList<ProposerSlashing, U16>,
    pub attester_slashings: VariableList<AttesterSlashingBase, U2>,
    pub attestations: VariableList<AttestationBase, U128>,
    pub deposits: VariableList<Deposit, U16>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, U16>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BodyAltair {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: VariableList<ProposerSlashing, U16>,
    pub attester_slashings: VariableList<AttesterSlashingBase, U2>,
    pub attestations: VariableList<AttestationBase, U128>,
    pub deposits: VariableList<Deposit, U16>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, U16>,
    pub sync_aggregate: SyncAggregate,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BodyBellatrix {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: VariableList<ProposerSlashing, U16>,
    pub attester_slashings: VariableList<AttesterSlashingBase, U2>,
    pub attestations: VariableList<AttestationBase, U128>,
    pub deposits: VariableList<Deposit, U16>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, U16>,
    pub sync_aggregate: SyncAggregate,
    pub execution_payload: ExecutionPayloadBellatrix<E>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BodyCapella {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: VariableList<ProposerSlashing, U16>,
    pub attester_slashings: VariableList<AttesterSlashingBase, U2>,
    pub attestations: VariableList<AttestationBase, U128>,
    pub deposits: VariableList<Deposit, U16>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, U16>,
    pub sync_aggregate: SyncAggregate,
    pub execution_payload: ExecutionPayloadCapella<E>,
    pub bls_to_execution_changes: VariableList<SignedBlsToExecutionChange, U16>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BodyDeneb {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: VariableList<ProposerSlashing, U16>,
    pub attester_slashings: VariableList<AttesterSlashingBase, U2>,
    pub attestations: VariableList<AttestationBase, U128>,
    pub deposits: VariableList<Deposit, U16>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, U16>,
    pub sync_aggregate: SyncAggregate,
    pub execution_payload: ExecutionPayloadDeneb<E>,
    pub bls_to_execution_changes: VariableList<SignedBlsToExecutionChange, U16>,
    pub blob_kzg_commitments: VariableList<KzgCommitment, U4096>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BodyElectra {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: VariableList<ProposerSlashing, U16>,
    pub attester_slashings: VariableList<AttesterSlashingElectra, U1>,
    pub attestations: VariableList<AttestationElectra, U8>,
    pub deposits: VariableList<Deposit, U16>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, U16>,
    pub sync_aggregate: SyncAggregate,
    pub execution_payload: ExecutionPayloadElectra<E>,
    pub bls_to_execution_changes: VariableList<SignedBlsToExecutionChange, U16>,
    pub blob_kzg_commitments: VariableList<KzgCommitment, U4096>,
    pub execution_requests: ExecutionRequestsElectra<E>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BodyFulu {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: VariableList<ProposerSlashing, U16>,
    pub attester_slashings: VariableList<AttesterSlashingElectra, U1>,
    pub attestations: VariableList<AttestationElectra, U8>,
    pub deposits: VariableList<Deposit, U16>,
    pub voluntary_exits: VariableList<SignedVoluntaryExit, U16>,
    pub sync_aggregate: SyncAggregate,
    pub execution_payload: ExecutionPayloadFulu<E>,
    pub bls_to_execution_changes: VariableList<SignedBlsToExecutionChange, U16>,
    pub blob_kzg_commitments: VariableList<KzgCommitment, U4096>,
    pub execution_requests: ExecutionRequestsElectra<E>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BuilderDepositRequest {
    pub pubkey: FixedVector<u8, ssz_types::typenum::U48>,
    pub withdrawal_credentials: Hash256,
    pub amount: u64,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BuilderExitRequest {
    pub source_address: Bytes20,
    pub pubkey: FixedVector<u8, ssz_types::typenum::U48>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(struct_behaviour = "progressive_container", active_fields(1, 1, 1, 1, 1))]
pub struct ExecutionRequestsGloas {
    pub deposits: ProgressiveVariableList<DepositRequest, U8192>,
    pub withdrawals: ProgressiveVariableList<WithdrawalRequest, U16>,
    pub consolidations: ProgressiveVariableList<ConsolidationRequest, U2>,
    pub builder_deposits: ProgressiveVariableList<BuilderDepositRequest, U256>,
    pub builder_exits: ProgressiveVariableList<BuilderExitRequest, U16>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(struct_behaviour = "progressive_container", active_fields(1, 1, 1))]
pub struct IndexedAttestationGloas {
    pub attesting_indices: ProgressiveVariableList<u64, U131072>,
    pub data: AttestationData,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AttesterSlashingGloas {
    pub attestation_1: IndexedAttestationGloas,
    pub attestation_2: IndexedAttestationGloas,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(struct_behaviour = "progressive_container", active_fields(1, 1, 1, 1))]
pub struct AttestationGloas {
    pub aggregation_bits: ProgressiveBitList,
    pub data: AttestationData,
    pub signature: Sig,
    pub committee_bits: BitVector<U64>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(
    struct_behaviour = "progressive_container",
    active_fields(1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1)
)]
pub struct ExecutionPayloadBid {
    pub parent_block_hash: Hash256,
    pub parent_block_root: Hash256,
    pub block_hash: Hash256,
    pub prev_randao: Hash256,
    pub fee_recipient: Bytes20,
    pub gas_limit: u64,
    pub builder_index: u64,
    pub slot: u64,
    pub value: u64,
    pub execution_payment: u64,
    pub blob_kzg_commitments: ProgressiveVariableList<KzgCommitment, U4096>,
    pub execution_requests_root: Hash256,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedExecutionPayloadBid {
    pub message: ExecutionPayloadBid,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct PayloadAttestationData {
    pub beacon_block_root: Hash256,
    pub slot: u64,
    pub payload_present: bool,
    pub blob_data_available: bool,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(struct_behaviour = "progressive_container", active_fields(1, 1, 1))]
pub struct PayloadAttestation {
    pub aggregation_bits: BitVector<U512>,
    pub data: PayloadAttestationData,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct PayloadAttestationMessage {
    pub validator_index: u64,
    pub data: PayloadAttestationData,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct ProposerPreferences {
    pub dependent_root: Hash256,
    pub proposal_slot: u64,
    pub validator_index: u64,
    pub fee_recipient: Bytes20,
    pub target_gas_limit: u64,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedProposerPreferences {
    pub message: ProposerPreferences,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(
    struct_behaviour = "progressive_container",
    active_fields(1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1)
)]
pub struct BodyGloas {
    pub randao_reveal: Sig,
    pub eth1_data: Eth1Data,
    pub graffiti: Hash256,
    pub proposer_slashings: ProgressiveVariableList<ProposerSlashing, U16>,
    pub attester_slashings: ProgressiveVariableList<AttesterSlashingGloas, U1>,
    pub attestations: ProgressiveVariableList<AttestationGloas, U8>,
    pub deposits: ProgressiveVariableList<Deposit, U16>,
    pub voluntary_exits: ProgressiveVariableList<SignedVoluntaryExit, U16>,
    pub sync_aggregate: SyncAggregate,
    pub bls_to_execution_changes: ProgressiveVariableList<SignedBlsToExecutionChange, U16>,
    pub signed_execution_payload_bid: SignedExecutionPayloadBid,
    pub payload_attestations: ProgressiveVariableList<PayloadAttestation, U4>,
    pub parent_execution_requests: ExecutionRequestsGloas,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(
    struct_behaviour = "progressive_container",
    active_fields(1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1)
)]
pub struct ExecutionPayloadGloas {
    pub parent_hash: Hash256,
    pub fee_recipient: Bytes20,
    pub state_root: Hash256,
    pub receipts_root: Hash256,
    pub logs_bloom: FixedVector<u8, U256>,
    pub prev_randao: Hash256,
    pub block_number: u64,
    pub gas_limit: u64,
    pub gas_used: u64,
    pub timestamp: u64,
    pub extra_data: VariableList<u8, U32>,
    pub base_fee_per_gas: Hash256,
    pub block_hash: Hash256,
    pub transactions: ProgressiveVariableList<ProgressiveVariableList<u8, U1073741824>, U1048576>,
    pub withdrawals: ProgressiveVariableList<Withdrawal, U16>,
    pub blob_gas_used: u64,
    pub excess_blob_gas: u64,
    pub block_access_list: ProgressiveVariableList<u8, U1073741824>,
    pub slot_number: u64,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
#[tree_hash(struct_behaviour = "progressive_container", active_fields(1, 1, 1, 1, 1))]
pub struct ExecutionPayloadEnvelope {
    pub payload: ExecutionPayloadGloas,
    pub execution_requests: ExecutionRequestsGloas,
    pub builder_index: u64,
    pub beacon_block_root: Hash256,
    pub parent_beacon_block_root: Hash256,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedExecutionPayloadEnvelope {
    pub message: ExecutionPayloadEnvelope,
    pub signature: Sig,
}

/// A signed beacon block of any fork, reduced to what the beacon block event reports.
pub trait SignedBlock: std::fmt::Debug + Send + Sync {
    /// The block's tree hash root, slot and proposer index.
    fn summary(&self) -> (Hash256, u64, u64);
}

macro_rules! block {
    ($block:ident, $signed:ident, $body:ty) => {
        #[derive(Debug, Clone, Encode, Decode, TreeHash)]
        pub struct $block {
            pub slot: u64,
            pub proposer_index: u64,
            pub parent_root: Hash256,
            pub state_root: Hash256,
            pub body: $body,
        }

        #[derive(Debug, Clone, Encode, Decode, TreeHash)]
        pub struct $signed {
            pub message: $block,
            pub signature: Sig,
        }

        impl SignedBlock for $signed {
            fn summary(&self) -> (Hash256, u64, u64) {
                (
                    self.message.tree_hash_root(),
                    self.message.slot,
                    self.message.proposer_index,
                )
            }
        }
    };
}

block!(BeaconBlockPhase0, SignedBeaconBlockPhase0, BodyPhase0);
block!(BeaconBlockAltair, SignedBeaconBlockAltair, BodyAltair);
block!(BeaconBlockBellatrix, SignedBeaconBlockBellatrix, BodyBellatrix);
block!(BeaconBlockCapella, SignedBeaconBlockCapella, BodyCapella);
block!(BeaconBlockDeneb, SignedBeaconBlockDeneb, BodyDeneb);
block!(BeaconBlockElectra, SignedBeaconBlockElectra, BodyElectra);
block!(BeaconBlockFulu, SignedBeaconBlockFulu, BodyFulu);
block!(BeaconBlockGloas, SignedBeaconBlockGloas, BodyGloas);

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AggregateAndProofBase {
    pub aggregator_index: u64,
    pub aggregate: AttestationBase,
    pub selection_proof: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedAggregateAndProofBase {
    pub message: AggregateAndProofBase,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AggregateAndProofElectra {
    pub aggregator_index: u64,
    pub aggregate: AttestationElectra,
    pub selection_proof: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedAggregateAndProofElectra {
    pub message: AggregateAndProofElectra,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct AggregateAndProofGloas {
    pub aggregator_index: u64,
    pub aggregate: AttestationGloas,
    pub selection_proof: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct SignedAggregateAndProofGloas {
    pub message: AggregateAndProofGloas,
    pub signature: Sig,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct BlobSidecar {
    pub index: u64,
    pub blob: FixedVector<u8, U131072>,
    pub kzg_commitment: KzgCommitment,
    pub kzg_proof: KzgProof,
    pub signed_block_header: SignedBeaconBlockHeader,
    pub kzg_commitment_inclusion_proof: FixedVector<Hash256, U17>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct DataColumnSidecarFulu {
    pub index: u64,
    pub column: VariableList<FixedVector<u8, U2048>, U4096>,
    pub kzg_commitments: VariableList<KzgCommitment, U4096>,
    pub kzg_proofs: VariableList<KzgProof, U4096>,
    pub signed_block_header: SignedBeaconBlockHeader,
    pub kzg_commitments_inclusion_proof: FixedVector<Hash256, U4>,
}

#[derive(Debug, Clone, Encode, Decode, TreeHash)]
pub struct DataColumnSidecarGloas {
    pub index: u64,
    pub column: ProgressiveVariableList<FixedVector<u8, U2048>, U4096>,
    pub kzg_proofs: ProgressiveVariableList<KzgProof, U4096>,
    pub slot: u64,
    pub beacon_block_root: Hash256,
}
