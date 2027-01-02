use std::future::ready;

use anyhow::Result;
use futures::{FutureExt, future::BoxFuture};
use xatu_proto::xatu::{
    self as x, BackfillingCheckpointMarker, CannonType as T, DecoratedEvent, cannon_location::Data,
};

use super::{
    Deriver, beacon_committee, beacon_state, block_operations, graffiti, proposer_duty, rewards, withdrawal,
};
use crate::{beacon::Block, events::Ctx, gloas, pq, pq_registrations};

pub(crate) type SlotEvents =
    for<'a> fn(&'a Deriver, &'a Block, u64) -> BoxFuture<'a, Result<Vec<DecoratedEvent>>>;
pub(crate) type EpochEvents = for<'a> fn(&'a Ctx, u64) -> BoxFuture<'a, Result<Vec<DecoratedEvent>>>;
pub(crate) type StateEvents = fn(&Ctx, &gloas::StateInput<'_>) -> Result<Vec<DecoratedEvent>>;

pub(crate) struct Spec {
    pub(crate) config_key: &'static str,
    pub(crate) cannon_type: T,
    pub(crate) module: &'static str,
    pub(crate) label: Option<&'static str>,
    pub(crate) fork: &'static str,
    pub(crate) iterator_look_ahead: u64,
    pub(crate) iterator_start: IteratorStart,
    pub(crate) single_epoch: bool,
    pub(crate) logs_failed_epoch: bool,
    pub(crate) start_log_name: Option<&'static str>,
    pub(crate) derive: Derive,
    pub(crate) location: fn(Option<BackfillingCheckpointMarker>) -> Data,
    pub(crate) marker: fn(&Data) -> Option<BackfillingCheckpointMarker>,
}

#[derive(Clone, Copy)]
pub(crate) enum IteratorStart {
    AtFork,
    Early(u64),
    Until(&'static str),
}

#[derive(Clone, Copy)]
pub(crate) enum Derive {
    Epochs { events: Events, look_ahead: LookAhead },
    SyncCommittee,
    Validators,
    BlockAccessList(SlotEvents),
    Phase0Reward,
}

#[derive(Clone, Copy)]
pub(crate) enum Events {
    Slots(SlotEvents),
    Api(EpochEvents),
    GloasState(StateEvents),
    GloasStateWithPrevious(StateEvents),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LookAhead {
    None,
    Blocks,
    BlocksFirst,
}

pub(crate) fn spec(cannon_type: T) -> Option<&'static Spec> {
    DERIVERS.iter().find(|spec| spec.cannon_type == cannon_type)
}

pub(crate) const DERIVERS: &[Spec] = &[
    Spec {
        config_key: "attesterSlashing",
        cannon_type: T::BeaconApiEthV2BeaconBlockAttesterSlashing,
        module: "cannon/event/beacon/eth/v2/attester_slashing",
        label: Some("Attester slashing"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| {
                ready(Ok(block_operations::attester_slashing_events(&d.ctx, block))).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockAttesterSlashing(x::CannonLocationEthV2BeaconBlockAttesterSlashing {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockAttesterSlashing(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "proposerSlashing",
        cannon_type: T::BeaconApiEthV2BeaconBlockProposerSlashing,
        module: "cannon/event/beacon/eth/v2/proposer_slashing",
        label: Some("Proposer slashing"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| {
                ready(Ok(block_operations::proposer_slashing_events(&d.ctx, block))).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockProposerSlashing(x::CannonLocationEthV2BeaconBlockProposerSlashing {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockProposerSlashing(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "voluntaryExit",
        cannon_type: T::BeaconApiEthV2BeaconBlockVoluntaryExit,
        module: "cannon/event/beacon/eth/v2/voluntary_exit",
        label: Some("Voluntary exit"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| {
                ready(Ok(block_operations::voluntary_exit_events(&d.ctx, block))).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockVoluntaryExit(x::CannonLocationEthV2BeaconBlockVoluntaryExit {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockVoluntaryExit(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "deposit",
        cannon_type: T::BeaconApiEthV2BeaconBlockDeposit,
        module: "cannon/event/beacon/eth/v2/deposit",
        label: Some("Deposit"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| {
                ready(Ok(block_operations::deposit_events(&d.ctx, block))).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockDeposit(x::CannonLocationEthV2BeaconBlockDeposit {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockDeposit(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "blsToExecutionChange",
        cannon_type: T::BeaconApiEthV2BeaconBlockBlsToExecutionChange,
        module: "cannon/event/beacon/eth/v2/bls_to_execution_change",
        label: Some("BLS to execution change"),
        fork: "capella",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| {
                ready(block_operations::bls_to_execution_change_events(&d.ctx, block)).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockBlsToExecutionChange(
                x::CannonLocationEthV2BeaconBlockBlsToExecutionChange {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockBlsToExecutionChange(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionTransaction",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionTransaction,
        module: "cannon/event/beacon/eth/v2/execution_transaction",
        label: Some("Execution transaction"),
        fork: "bellatrix",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.execution_transactions(block, slot).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionTransaction(
                x::CannonLocationEthV2BeaconBlockExecutionTransaction {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionTransaction(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "withdrawal",
        cannon_type: T::BeaconApiEthV2BeaconBlockWithdrawal,
        module: "cannon/event/beacon/eth/v2/withdrawal",
        label: Some("Withdrawal"),
        fork: "capella",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                withdrawal::withdrawal_events(&d.ctx, block, slot).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockWithdrawal(x::CannonLocationEthV2BeaconBlockWithdrawal {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockWithdrawal(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconBlock",
        cannon_type: T::BeaconApiEthV2BeaconBlock,
        module: "cannon/event/beacon/eth/v2/beacon_block",
        label: Some("Beacon block"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.beacon_block_events(block, slot).boxed()),
            look_ahead: LookAhead::BlocksFirst,
        },
        location: |marker| {
            Data::EthV2BeaconBlock(x::CannonLocationEthV2BeaconBlock {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlock(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconBlobSidecar",
        cannon_type: T::BeaconApiEthV1BeaconBlobSidecar,
        module: "cannon/event/beacon/eth/v1/beacon_blob",
        label: Some("Beacon blob"),
        fork: "deneb",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.blob_sidecars(block, slot).boxed()),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconBlobSidecar(x::CannonLocationEthV1BeaconBlobSidecar {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconBlobSidecar(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "proposerDuty",
        cannon_type: T::BeaconApiEthV1ProposerDuty,
        module: "cannon/event/beacon/eth/v1/proposer_duty",
        label: Some("Proposer duty"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| proposer_duty::proposer_duty_events(ctx, epoch).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV1BeaconProposerDuty(x::CannonLocationEthV1BeaconProposerDuty {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconProposerDuty(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "elaboratedAttestation",
        cannon_type: T::BeaconApiEthV2BeaconBlockElaboratedAttestation,
        module: "cannon/event/beacon/eth/v2/elaborated_attestation",
        label: Some("Elaborated attestation"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| d.elaborated_attestations(block).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockElaboratedAttestation(
                x::CannonLocationEthV2BeaconBlockElaboratedAttestation {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockElaboratedAttestation(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "pqAttestationSummary",
        cannon_type: T::BeaconApiEthV2BeaconBlockPqAttestationSummary,
        module: "cannon/event/beacon/eth/v2/pq_attestation_summary",
        label: Some("PQ attestation summary"),
        fork: "pq",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| d.pq_attestation_summary(block).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockPqAttestationSummary(
                x::CannonLocationEthV2BeaconBlockPqAttestationSummary {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockPqAttestationSummary(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconValidators",
        cannon_type: T::BeaconApiEthV1BeaconValidators,
        module: "cannon/event/beacon/eth/v1/validators",
        label: Some("Validator states"),
        fork: "phase0",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Validators,
        location: |marker| {
            Data::EthV1BeaconValidators(x::CannonLocationEthV1BeaconValidators {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconValidators(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconCommittee",
        cannon_type: T::BeaconApiEthV1BeaconCommittee,
        module: "cannon/event/beacon/eth/v1/beacon_committee",
        label: Some("Beacon committee"),
        fork: "phase0",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| beacon_committee::beacon_committee_events(ctx, epoch).boxed()),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconCommittee(x::CannonLocationEthV1BeaconCommittee {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconCommittee(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconSyncCommittee",
        cannon_type: T::BeaconApiEthV1BeaconSyncCommittee,
        module: "cannon/event/beacon/eth/v1/beacon_sync_committee",
        label: Some("Beacon sync committee"),
        fork: "altair",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::SyncCommittee,
        location: |marker| {
            Data::EthV1BeaconSyncCommittee(x::CannonLocationEthV1BeaconSyncCommittee {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconSyncCommittee(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconBlockSyncAggregate",
        cannon_type: T::BeaconApiEthV2BeaconBlockSyncAggregate,
        module: "cannon/event/beacon/eth/v2/beacon_block_sync_aggregate",
        label: Some("Beacon block sync aggregate"),
        fork: "altair",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.sync_aggregate(block, slot).boxed()),
            look_ahead: LookAhead::BlocksFirst,
        },
        location: |marker| {
            Data::EthV2BeaconBlockSyncAggregate(x::CannonLocationEthV2BeaconBlockSyncAggregate {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockSyncAggregate(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconBlockGraffiti",
        cannon_type: T::BeaconApiEthV2BeaconBlockGraffiti,
        module: "cannon/event/beacon/eth/v2/beacon_block_graffiti",
        label: Some("Beacon block graffiti"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| ready(Ok(graffiti::graffiti_events(&d.ctx, block))).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockGraffiti(x::CannonLocationEthV2BeaconBlockGraffiti {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockGraffiti(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestDeposit",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestDeposit,
        module: "cannon/event/beacon/eth/v2/execution_request_deposit",
        label: Some("Execution request deposit"),
        fork: "electra",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.execution_request_deposits(block, slot).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestDeposit(
                x::CannonLocationEthV2BeaconBlockExecutionRequestDeposit {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestDeposit(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestWithdrawal",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestWithdrawal,
        module: "cannon/event/beacon/eth/v2/execution_request_withdrawal",
        label: Some("Execution request withdrawal"),
        fork: "electra",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.execution_request_withdrawals(block, slot).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestWithdrawal(
                x::CannonLocationEthV2BeaconBlockExecutionRequestWithdrawal {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestWithdrawal(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestConsolidation",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestConsolidation,
        module: "cannon/event/beacon/eth/v2/execution_request_consolidation",
        label: Some("Execution request consolidation"),
        fork: "electra",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.execution_request_consolidations(block, slot).boxed()),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestConsolidation(
                x::CannonLocationEthV2BeaconBlockExecutionRequestConsolidation {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestConsolidation(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "blockReward",
        cannon_type: T::BeaconApiEthV1BeaconBlockReward,
        module: "cannon/event/beacon/eth/v1/block_reward",
        label: Some("Block reward"),
        fork: "altair",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| d.block_reward(block, slot).boxed()),
            look_ahead: LookAhead::BlocksFirst,
        },
        location: |marker| {
            Data::EthV1BeaconBlockReward(x::CannonLocationEthV1BeaconBlockReward {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconBlockReward(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "attestationReward",
        cannon_type: T::BeaconApiEthV1BeaconAttestationReward,
        module: "cannon/event/beacon/eth/v1/attestation_reward",
        label: Some("Attestation reward"),
        fork: "altair",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::Early(1),
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| rewards::attestation_reward_events(ctx, epoch).boxed()),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconAttestationReward(x::CannonLocationEthV1BeaconAttestationReward {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconAttestationReward(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "phase0Reward",
        cannon_type: T::BeaconApiEthV1BeaconPhase0Reward,
        module: "cannon/event/beacon/eth/v1/phase0_reward",
        label: Some("Phase0 reward"),
        fork: "phase0",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::Until("altair"),
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Phase0Reward,
        location: |marker| {
            Data::EthV1BeaconPhase0Reward(x::CannonLocationEthV1BeaconPhase0Reward {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconPhase0Reward(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "syncCommitteeReward",
        cannon_type: T::BeaconApiEthV1BeaconSyncCommitteeReward,
        module: "cannon/event/beacon/eth/v1/sync_committee_reward",
        label: Some("Sync committee reward"),
        fork: "altair",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| d.sync_committee_rewards(block).boxed()),
            look_ahead: LookAhead::BlocksFirst,
        },
        location: |marker| {
            Data::EthV1BeaconSyncCommitteeReward(x::CannonLocationEthV1BeaconSyncCommitteeReward {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconSyncCommitteeReward(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "randao",
        cannon_type: T::BeaconApiEthV1BeaconStateRandao,
        module: "cannon/event/beacon/eth/v1/randao",
        label: Some("Randao"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| beacon_state::randao_events(ctx, epoch).boxed()),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateRandao(x::CannonLocationEthV1BeaconStateRandao {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStateRandao(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "finalityCheckpoint",
        cannon_type: T::BeaconApiEthV1BeaconStateFinalityCheckpoint,
        module: "cannon/event/beacon/eth/v1/finality_checkpoint",
        label: Some("Finality checkpoint"),
        fork: "phase0",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| beacon_state::finality_checkpoint_events(ctx, epoch).boxed()),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateFinalityCheckpoint(x::CannonLocationEthV1BeaconStateFinalityCheckpoint {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStateFinalityCheckpoint(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStatePendingDeposit",
        cannon_type: T::BeaconApiEthV1BeaconStatePendingDeposit,
        module: "cannon/event/beacon/eth/v1/beacon_state_pending_deposit",
        label: Some("Pending deposit"),
        fork: "electra",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: Some("BeaconStatePendingDepositDeriver"),
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| beacon_state::pending_deposit_events(ctx, epoch).boxed()),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStatePendingDeposit(x::CannonLocationEthV1BeaconStatePendingDeposit {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStatePendingDeposit(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStatePendingPartialWithdrawal",
        cannon_type: T::BeaconApiEthV1BeaconStatePendingPartialWithdrawal,
        module: "cannon/event/beacon/eth/v1/beacon_state_pending_partial_withdrawal",
        label: Some("Pending partial withdrawal"),
        fork: "electra",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: Some("BeaconStatePendingPartialWithdrawalDeriver"),
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| {
                beacon_state::pending_partial_withdrawal_events(ctx, epoch).boxed()
            }),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStatePendingPartialWithdrawal(
                x::CannonLocationEthV1BeaconStatePendingPartialWithdrawal {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV1BeaconStatePendingPartialWithdrawal(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStatePendingConsolidation",
        cannon_type: T::BeaconApiEthV1BeaconStatePendingConsolidation,
        module: "cannon/event/beacon/eth/v1/beacon_state_pending_consolidation",
        label: Some("Pending consolidation"),
        fork: "electra",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: true,
        start_log_name: Some("BeaconStatePendingConsolidationDeriver"),
        derive: Derive::Epochs {
            events: Events::Api(|ctx, epoch| beacon_state::pending_consolidation_events(ctx, epoch).boxed()),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStatePendingConsolidation(
                x::CannonLocationEthV1BeaconStatePendingConsolidation {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV1BeaconStatePendingConsolidation(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStatePtcMember",
        cannon_type: T::BeaconApiEthV1BeaconStatePtcMember,
        module: "cannon/event/beacon/eth/v1/beacon_state_ptc_member",
        label: None,
        fork: "gloas",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasState(gloas::ptc_members),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStatePtcMember(x::CannonLocationEthV1BeaconStatePtcMember {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStatePtcMember(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStateAttestingSet",
        cannon_type: T::BeaconApiEthV1BeaconStateAttestingSet,
        module: "cannon/event/beacon/eth/v1/beacon_state_attesting_set",
        label: None,
        fork: "pq",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasState(pq::attesting_set),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateAttestingSet(x::CannonLocationEthV1BeaconStateAttestingSet {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStateAttestingSet(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStatePreregistration",
        cannon_type: T::BeaconApiEthV1BeaconStatePreregistration,
        module: "cannon/event/beacon/eth/v1/beacon_state_preregistration",
        label: None,
        fork: "pq",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasStateWithPrevious(pq::preregistrations),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStatePreregistration(x::CannonLocationEthV1BeaconStatePreregistration {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStatePreregistration(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStateValidatorPqKey",
        cannon_type: T::BeaconApiEthV1BeaconStateValidatorPqKey,
        module: "cannon/event/beacon/eth/v1/beacon_state_validator_pq_key",
        label: None,
        fork: "pq",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasStateWithPrevious(pq::validator_pq_keys),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateValidatorPqKey(x::CannonLocationEthV1BeaconStateValidatorPqKey {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStateValidatorPqKey(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStatePqRegistration",
        cannon_type: T::BeaconApiEthV1BeaconStatePqRegistration,
        module: "cannon/event/beacon/eth/v1/beacon_state_pq_registration",
        label: None,
        fork: "heze",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasStateWithPrevious(|ctx, input| Ok(pq_registrations::changes(ctx, input))),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStatePqRegistration(x::CannonLocationEthV1BeaconStatePqRegistration {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStatePqRegistration(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStateBuilder",
        cannon_type: T::BeaconApiEthV1BeaconStateBuilder,
        module: "cannon/event/beacon/eth/v1/beacon_state_builder",
        label: None,
        fork: "gloas",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasState(|ctx, input| Ok(gloas::builders(ctx, input))),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateBuilder(x::CannonLocationEthV1BeaconStateBuilder {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV1BeaconStateBuilder(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStateBuilderPendingPayment",
        cannon_type: T::BeaconApiEthV1BeaconStateBuilderPendingPayment,
        module: "cannon/event/beacon/eth/v1/beacon_state_builder_pending_payment",
        label: None,
        fork: "gloas",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasState(gloas::builder_pending_payments),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateBuilderPendingPayment(
                x::CannonLocationEthV1BeaconStateBuilderPendingPayment {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV1BeaconStateBuilderPendingPayment(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStateBuilderPendingWithdrawal",
        cannon_type: T::BeaconApiEthV1BeaconStateBuilderPendingWithdrawal,
        module: "cannon/event/beacon/eth/v1/beacon_state_builder_pending_withdrawal",
        label: None,
        fork: "gloas",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasState(|ctx, input| Ok(gloas::builder_pending_withdrawals(ctx, input))),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateBuilderPendingWithdrawal(
                x::CannonLocationEthV1BeaconStateBuilderPendingWithdrawal {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV1BeaconStateBuilderPendingWithdrawal(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "beaconStateExecutionPayloadAvailability",
        cannon_type: T::BeaconApiEthV1BeaconStateExecutionPayloadAvailability,
        module: "cannon/event/beacon/eth/v1/beacon_state_execution_payload_availability",
        label: None,
        fork: "gloas",
        iterator_look_ahead: 2,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::GloasState(gloas::payload_availability),
            look_ahead: LookAhead::None,
        },
        location: |marker| {
            Data::EthV1BeaconStateExecutionPayloadAvailability(
                x::CannonLocationEthV1BeaconStateExecutionPayloadAvailability {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV1BeaconStateExecutionPayloadAvailability(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "blockAccessList",
        cannon_type: T::BeaconApiEthV2BeaconBlockAccessList,
        module: "cannon/event/beacon/eth/v2/block_access_list",
        label: Some("Block access list"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: true,
        logs_failed_epoch: true,
        start_log_name: None,
        derive: Derive::BlockAccessList(|d, block, slot| {
            d.envelope_events(block, slot, |ctx, id, _, envelope| {
                Ok(gloas::access_list(ctx, id, envelope))
            })
            .boxed()
        }),
        location: |marker| {
            Data::EthV2BeaconBlockAccessList(x::CannonLocationEthV2BeaconBlockAccessList {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockAccessList(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "payloadAttestation",
        cannon_type: T::BeaconApiEthV2BeaconBlockPayloadAttestation,
        module: "cannon/event/beacon/eth/v2/payload_attestation",
        label: Some("Payload attestation"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| {
                ready(Ok(gloas::payload_attestations(&d.ctx, block))).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockPayloadAttestation(x::CannonLocationEthV2BeaconBlockPayloadAttestation {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockPayloadAttestation(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionPayloadBid",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionPayloadBid,
        module: "cannon/event/beacon/eth/v2/execution_payload_bid",
        label: Some("Execution payload bid"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, _| {
                ready(Ok(gloas::execution_payload_bid(&d.ctx, block))).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionPayloadBid(x::CannonLocationEthV2BeaconBlockExecutionPayloadBid {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionPayloadBid(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestBuilderDeposit",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderDeposit,
        module: "cannon/event/beacon/eth/v2/execution_request_builder_deposit",
        label: Some("Execution request builder deposit"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, |ctx, id, _, envelope| {
                    Ok(gloas::builder_deposits(ctx, id, envelope))
                })
                .boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestBuilderDeposit(
                x::CannonLocationEthV2BeaconBlockExecutionRequestBuilderDeposit {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestBuilderDeposit(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestBuilderExit",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderExit,
        module: "cannon/event/beacon/eth/v2/execution_request_builder_exit",
        label: Some("Execution request builder exit"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, |ctx, id, _, envelope| {
                    Ok(gloas::builder_exits(ctx, id, envelope))
                })
                .boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestBuilderExit(
                x::CannonLocationEthV2BeaconBlockExecutionRequestBuilderExit {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestBuilderExit(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestValidatorPqRegistration",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestValidatorPqRegistration,
        module: "cannon/event/beacon/eth/v2/execution_request_validator_pq_registration",
        label: Some("Execution request validator PQ registration"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, |ctx, id, _, envelope| {
                    Ok(gloas::validator_pq_registrations(ctx, id, envelope))
                })
                .boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestValidatorPqRegistration(
                x::CannonLocationEthV2BeaconBlockExecutionRequestValidatorPqRegistration {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestValidatorPqRegistration(d) => {
                d.backfilling_checkpoint_marker
            }
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestBuilderPqRegistration",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderPqRegistration,
        module: "cannon/event/beacon/eth/v2/execution_request_builder_pq_registration",
        label: Some("Execution request builder PQ registration"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, |ctx, id, _, envelope| {
                    Ok(gloas::builder_pq_registrations(ctx, id, envelope))
                })
                .boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestBuilderPqRegistration(
                x::CannonLocationEthV2BeaconBlockExecutionRequestBuilderPqRegistration {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestBuilderPqRegistration(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestVoluntaryExit",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestVoluntaryExit,
        module: "cannon/event/beacon/eth/v2/execution_request_voluntary_exit",
        label: Some("Execution request voluntary exit"),
        fork: "pq",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, |ctx, id, _, envelope| {
                    Ok(pq::voluntary_exit_requests(ctx, id, envelope))
                })
                .boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestVoluntaryExit(
                x::CannonLocationEthV2BeaconBlockExecutionRequestVoluntaryExit {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestVoluntaryExit(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestValidatorPreregistration",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestValidatorPreregistration,
        module: "cannon/event/beacon/eth/v2/execution_request_validator_preregistration",
        label: Some("Execution request validator preregistration"),
        fork: "pq",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, |ctx, id, _, envelope| {
                    Ok(pq::validator_preregistration_requests(ctx, id, envelope))
                })
                .boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestValidatorPreregistration(
                x::CannonLocationEthV2BeaconBlockExecutionRequestValidatorPreregistration {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestValidatorPreregistration(d) => {
                d.backfilling_checkpoint_marker
            }
            _ => None,
        },
    },
    Spec {
        config_key: "executionRequestBuilderPreregistration",
        cannon_type: T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderPreregistration,
        module: "cannon/event/beacon/eth/v2/execution_request_builder_preregistration",
        label: Some("Execution request builder preregistration"),
        fork: "pq",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, |ctx, id, _, envelope| {
                    Ok(pq::builder_preregistration_requests(ctx, id, envelope))
                })
                .boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockExecutionRequestBuilderPreregistration(
                x::CannonLocationEthV2BeaconBlockExecutionRequestBuilderPreregistration {
                    backfilling_checkpoint_marker: marker,
                },
            )
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockExecutionRequestBuilderPreregistration(d) => {
                d.backfilling_checkpoint_marker
            }
            _ => None,
        },
    },
    Spec {
        config_key: "blockAccessListSummary",
        cannon_type: T::BeaconApiEthV2BeaconBlockAccessListSummary,
        module: "cannon/event/beacon/eth/v2/block_access_list_summary",
        label: Some("Block access list summary"),
        fork: "gloas",
        iterator_look_ahead: 3,
        iterator_start: IteratorStart::AtFork,
        single_epoch: false,
        logs_failed_epoch: false,
        start_log_name: None,
        derive: Derive::Epochs {
            events: Events::Slots(|d, block, slot| {
                d.envelope_events(block, slot, gloas::access_list_summary).boxed()
            }),
            look_ahead: LookAhead::Blocks,
        },
        location: |marker| {
            Data::EthV2BeaconBlockAccessListSummary(x::CannonLocationEthV2BeaconBlockAccessListSummary {
                backfilling_checkpoint_marker: marker,
            })
        },
        marker: |data| match data {
            Data::EthV2BeaconBlockAccessListSummary(d) => d.backfilling_checkpoint_marker,
            _ => None,
        },
    },
];

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::config::ConsensusConfig;

    #[test]
    fn every_consensus_config_key_configures_its_own_deriver() {
        let serde_yaml::Value::Mapping(defaults) = serde_yaml::to_value(ConsensusConfig::default()).unwrap()
        else {
            unreachable!("the consensus config serialises to a mapping");
        };
        let yaml_keys: Vec<&str> = defaults.keys().map(|k| k.as_str().unwrap()).collect();
        let config_keys: Vec<&str> = ConsensusConfig::default()
            .all()
            .into_iter()
            .map(|(key, _)| key)
            .collect();
        assert_eq!(config_keys, yaml_keys);
        let table: HashSet<&str> = DERIVERS.iter().map(|spec| spec.config_key).collect();
        assert_eq!(table.len(), DERIVERS.len());
        assert_eq!(config_keys.iter().copied().collect::<HashSet<_>>(), table);

        for key in config_keys {
            let config: ConsensusConfig =
                serde_yaml::from_str(&format!("{key}:\n  iterator:\n    backfill:\n      toEpoch: 7\n"))
                    .unwrap();
            for (name, runtime) in config.all() {
                let expected = if name == key { 7 } else { 0 };
                assert_eq!(
                    runtime.iterator.backfill.to_epoch, expected,
                    "{key} configures {name}"
                );
            }
        }
    }

    #[test]
    fn every_deriver_reads_only_its_own_location() {
        let types: HashSet<T> = DERIVERS.iter().map(|spec| spec.cannon_type).collect();
        assert_eq!(types.len(), DERIVERS.len());
        let marker = BackfillingCheckpointMarker {
            finalized_epoch: 3,
            backfill_epoch: 2,
        };
        for spec in DERIVERS {
            let location = (spec.location)(Some(marker));
            for other in DERIVERS {
                let expected = std::ptr::eq(spec, other).then_some(marker);
                assert_eq!(
                    (other.marker)(&location),
                    expected,
                    "{} reading the location of {}",
                    other.config_key,
                    spec.config_key
                );
            }
        }
    }
}
