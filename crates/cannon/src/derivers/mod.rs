mod beacon_block;
mod beacon_committee;
mod beacon_state;
mod blob_sidecar;
mod block_access_list;
mod block_operations;
mod elaborated_attestation;
mod execution_requests;
mod execution_transaction;
mod gloas_envelope;
mod gloas_state;
mod graffiti;
mod phase0_reward;
mod proposer_duty;
mod rewards;
mod sync_aggregate;
mod sync_committee;
mod validators;
mod withdrawal;

use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow};
use eth2::types::SyncCommitteeByValidatorIndices;
use futures::{StreamExt, TryStreamExt};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use types::{ForkName, ListRef, SignedBeaconBlock};
use xatu_proto::xatu::{CannonType, DecoratedEvent};

use crate::{
    beacon::{E, SharedEnvelope},
    config::DeriverConfig,
    events::Ctx,
    gloas,
    iterator::{BackfillingCheckpoint, Position},
    output::Output,
    phase0::EpochRewards,
    steps,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    AttesterSlashing,
    ProposerSlashing,
    VoluntaryExit,
    Deposit,
    BlsToExecutionChange,
    ExecutionTransaction,
    Withdrawal,
    BeaconBlock,
    BlobSidecar,
    ElaboratedAttestation,
    SyncAggregate,
    Graffiti,
    ExecutionRequestDeposit,
    ExecutionRequestWithdrawal,
    ExecutionRequestConsolidation,
    BlockReward,
    SyncCommitteeReward,
    ProposerDuty,
    BeaconValidators,
    BeaconCommittee,
    BeaconSyncCommittee,
    AttestationReward,
    Randao,
    FinalityCheckpoint,
    PendingDeposit,
    PendingPartialWithdrawal,
    PendingConsolidation,
    Phase0Reward,
    PtcMember,
    StateBuilder,
    BuilderPendingPayment,
    BuilderPendingWithdrawal,
    PayloadAvailability,
    BlockAccessList,
    PayloadAttestation,
    ExecutionPayloadBid,
    BuilderDeposit,
    BuilderExit,
    BlockAccessListSummary,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum LookAhead {
    None,
    Blocks,
    BlocksFirst,
    Validators,
}

impl Kind {
    fn look_ahead(self) -> LookAhead {
        match self {
            Self::BeaconBlock
            | Self::SyncAggregate
            | Self::BlockReward
            | Self::SyncCommitteeReward
            | Self::Phase0Reward
            | Self::BlockAccessList => LookAhead::BlocksFirst,
            Self::BlobSidecar
            | Self::BeaconCommittee
            | Self::BeaconSyncCommittee
            | Self::AttestationReward
            | Self::Randao
            | Self::FinalityCheckpoint
            | Self::PendingDeposit
            | Self::PendingPartialWithdrawal
            | Self::PendingConsolidation
            | Self::PtcMember
            | Self::StateBuilder
            | Self::BuilderPendingPayment
            | Self::BuilderPendingWithdrawal
            | Self::PayloadAvailability => LookAhead::None,
            Self::BeaconValidators => LookAhead::Validators,
            _ => LookAhead::Blocks,
        }
    }

    fn logs_failed_epoch(self) -> bool {
        matches!(
            self,
            Self::AttestationReward
                | Self::BlockReward
                | Self::SyncCommitteeReward
                | Self::Randao
                | Self::FinalityCheckpoint
                | Self::PendingDeposit
                | Self::PendingPartialWithdrawal
                | Self::PendingConsolidation
                | Self::BeaconValidators
                | Self::Phase0Reward
                | Self::BlockAccessList
        ) || self.gloas_state()
    }

    fn gloas_state(self) -> bool {
        matches!(
            self,
            Self::PtcMember
                | Self::StateBuilder
                | Self::BuilderPendingPayment
                | Self::BuilderPendingWithdrawal
                | Self::PayloadAvailability
        )
    }

    fn per_slot(self) -> bool {
        !matches!(
            self,
            Self::ProposerDuty
                | Self::BeaconValidators
                | Self::BeaconCommittee
                | Self::BeaconSyncCommittee
                | Self::AttestationReward
                | Self::Randao
                | Self::FinalityCheckpoint
                | Self::PendingDeposit
                | Self::PendingPartialWithdrawal
                | Self::PendingConsolidation
        ) && !self.gloas_state()
    }
}

fn identity(t: CannonType) -> (&'static str, Option<&'static str>) {
    use CannonType as T;
    match t {
        T::BeaconApiEthV2BeaconBlockAttesterSlashing => (
            "cannon/event/beacon/eth/v2/attester_slashing",
            Some("Attester slashing"),
        ),
        T::BeaconApiEthV2BeaconBlockProposerSlashing => (
            "cannon/event/beacon/eth/v2/proposer_slashing",
            Some("Proposer slashing"),
        ),
        T::BeaconApiEthV2BeaconBlockVoluntaryExit => (
            "cannon/event/beacon/eth/v2/voluntary_exit",
            Some("Voluntary exit"),
        ),
        T::BeaconApiEthV2BeaconBlockDeposit => ("cannon/event/beacon/eth/v2/deposit", Some("Deposit")),
        T::BeaconApiEthV2BeaconBlockBlsToExecutionChange => (
            "cannon/event/beacon/eth/v2/bls_to_execution_change",
            Some("BLS to execution change"),
        ),
        T::BeaconApiEthV2BeaconBlockExecutionTransaction => (
            "cannon/event/beacon/eth/v2/execution_transaction",
            Some("Execution transaction"),
        ),
        T::BeaconApiEthV2BeaconBlockWithdrawal => {
            ("cannon/event/beacon/eth/v2/withdrawal", Some("Withdrawal"))
        }
        T::BeaconApiEthV2BeaconBlock => ("cannon/event/beacon/eth/v2/beacon_block", Some("Beacon block")),
        T::BeaconApiEthV1BeaconBlobSidecar => ("cannon/event/beacon/eth/v1/beacon_blob", Some("Beacon blob")),
        T::BeaconApiEthV1ProposerDuty => ("cannon/event/beacon/eth/v1/proposer_duty", Some("Proposer duty")),
        T::BeaconApiEthV2BeaconBlockElaboratedAttestation => (
            "cannon/event/beacon/eth/v2/elaborated_attestation",
            Some("Elaborated attestation"),
        ),
        T::BeaconApiEthV1BeaconValidators => {
            ("cannon/event/beacon/eth/v1/validators", Some("Validator states"))
        }
        T::BeaconApiEthV1BeaconCommittee => (
            "cannon/event/beacon/eth/v1/beacon_committee",
            Some("Beacon committee"),
        ),
        T::BeaconApiEthV1BeaconSyncCommittee => (
            "cannon/event/beacon/eth/v1/beacon_sync_committee",
            Some("Beacon sync committee"),
        ),
        T::BeaconApiEthV2BeaconBlockSyncAggregate => (
            "cannon/event/beacon/eth/v2/beacon_block_sync_aggregate",
            Some("Beacon block sync aggregate"),
        ),
        T::BeaconApiEthV2BeaconBlockGraffiti => (
            "cannon/event/beacon/eth/v2/beacon_block_graffiti",
            Some("Beacon block graffiti"),
        ),
        T::BeaconApiEthV2BeaconBlockExecutionRequestDeposit => (
            "cannon/event/beacon/eth/v2/execution_request_deposit",
            Some("Execution request deposit"),
        ),
        T::BeaconApiEthV2BeaconBlockExecutionRequestWithdrawal => (
            "cannon/event/beacon/eth/v2/execution_request_withdrawal",
            Some("Execution request withdrawal"),
        ),
        T::BeaconApiEthV2BeaconBlockExecutionRequestConsolidation => (
            "cannon/event/beacon/eth/v2/execution_request_consolidation",
            Some("Execution request consolidation"),
        ),
        T::BeaconApiEthV1BeaconBlockReward => {
            ("cannon/event/beacon/eth/v1/block_reward", Some("Block reward"))
        }
        T::BeaconApiEthV1BeaconAttestationReward => (
            "cannon/event/beacon/eth/v1/attestation_reward",
            Some("Attestation reward"),
        ),
        T::BeaconApiEthV1BeaconPhase0Reward => {
            ("cannon/event/beacon/eth/v1/phase0_reward", Some("Phase0 reward"))
        }
        T::BeaconApiEthV1BeaconSyncCommitteeReward => (
            "cannon/event/beacon/eth/v1/sync_committee_reward",
            Some("Sync committee reward"),
        ),
        T::BeaconApiEthV1BeaconStateRandao => ("cannon/event/beacon/eth/v1/randao", Some("Randao")),
        T::BeaconApiEthV1BeaconStateFinalityCheckpoint => (
            "cannon/event/beacon/eth/v1/finality_checkpoint",
            Some("Finality checkpoint"),
        ),
        T::BeaconApiEthV1BeaconStatePendingDeposit => (
            "cannon/event/beacon/eth/v1/beacon_state_pending_deposit",
            Some("Pending deposit"),
        ),
        T::BeaconApiEthV1BeaconStatePendingPartialWithdrawal => (
            "cannon/event/beacon/eth/v1/beacon_state_pending_partial_withdrawal",
            Some("Pending partial withdrawal"),
        ),
        T::BeaconApiEthV1BeaconStatePendingConsolidation => (
            "cannon/event/beacon/eth/v1/beacon_state_pending_consolidation",
            Some("Pending consolidation"),
        ),
        T::BeaconApiEthV1BeaconStatePtcMember => ("cannon/event/beacon/eth/v1/beacon_state_ptc_member", None),
        T::BeaconApiEthV1BeaconStateBuilder => ("cannon/event/beacon/eth/v1/beacon_state_builder", None),
        T::BeaconApiEthV1BeaconStateBuilderPendingPayment => (
            "cannon/event/beacon/eth/v1/beacon_state_builder_pending_payment",
            None,
        ),
        T::BeaconApiEthV1BeaconStateBuilderPendingWithdrawal => (
            "cannon/event/beacon/eth/v1/beacon_state_builder_pending_withdrawal",
            None,
        ),
        T::BeaconApiEthV1BeaconStateExecutionPayloadAvailability => (
            "cannon/event/beacon/eth/v1/beacon_state_execution_payload_availability",
            None,
        ),
        T::BeaconApiEthV2BeaconBlockAccessList => (
            "cannon/event/beacon/eth/v2/block_access_list",
            Some("Block access list"),
        ),
        T::BeaconApiEthV2BeaconBlockPayloadAttestation => (
            "cannon/event/beacon/eth/v2/payload_attestation",
            Some("Payload attestation"),
        ),
        T::BeaconApiEthV2BeaconBlockExecutionPayloadBid => (
            "cannon/event/beacon/eth/v2/execution_payload_bid",
            Some("Execution payload bid"),
        ),
        T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderDeposit => (
            "cannon/event/beacon/eth/v2/execution_request_builder_deposit",
            Some("Execution request builder deposit"),
        ),
        T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderExit => (
            "cannon/event/beacon/eth/v2/execution_request_builder_exit",
            Some("Execution request builder exit"),
        ),
        T::BeaconApiEthV2BeaconBlockAccessListSummary => (
            "cannon/event/beacon/eth/v2/block_access_list_summary",
            Some("Block access list summary"),
        ),
        _ => ("cannon/event", None),
    }
}

fn fork_version(fork: &str) -> u64 {
    fork.parse::<ForkName>().map_or(0, |f| f as u64 + 1)
}

pub(crate) struct Deriver {
    pub(crate) kind: Kind,
    pub(crate) cannon_type: CannonType,
    pub(crate) fork: &'static str,
    pub(crate) cfg: DeriverConfig,
    pub(crate) iterator: BackfillingCheckpoint,
    pub(crate) ctx: Arc<Ctx>,
    sync_committees: Mutex<HashMap<u64, Arc<SyncCommitteeByValidatorIndices>>>,
    phase0_states: Mutex<HashMap<u64, Arc<EpochRewards>>>,
    bal_resume: Mutex<Option<(u64, u64)>>,
}
impl Deriver {
    pub(crate) fn new(
        kind: Kind,
        cannon_type: CannonType,
        fork: &'static str,
        cfg: DeriverConfig,
        iterator: BackfillingCheckpoint,
        ctx: Arc<Ctx>,
    ) -> Self {
        Self {
            kind,
            cannon_type,
            fork,
            cfg,
            iterator,
            ctx,
            sync_committees: Mutex::new(HashMap::new()),
            phase0_states: Mutex::new(HashMap::new()),
            bal_resume: Mutex::new(None),
        }
    }

    fn type_name(&self) -> &'static str {
        self.cannon_type.as_str_name()
    }

    pub(crate) async fn run(self: Arc<Self>, output: Arc<Output>, stop: CancellationToken) -> Result<()> {
        if stop.run_until_cancelled(self.wait_for_fork()).await.is_none() {
            return Ok(());
        }
        tracing::info!(deriver = self.type_name(), "Starting cannon event deriver");
        let (module, label) = identity(self.cannon_type);
        let name = self.type_name();
        if let Some(label) = label {
            let pending = match self.kind {
                Kind::PendingDeposit => Some("BeaconStatePendingDepositDeriver"),
                Kind::PendingPartialWithdrawal => Some("BeaconStatePendingPartialWithdrawalDeriver"),
                Kind::PendingConsolidation => Some("BeaconStatePendingConsolidationDeriver"),
                _ => None,
            };
            if let Some(deriver) = pending {
                tracing::info!(
                    module,
                    r#type = name,
                    enabled = self.cfg.enabled,
                    "Starting {deriver}"
                );
            }
            if self.kind == Kind::BeaconValidators {
                tracing::info!(
                    module,
                    r#type = name,
                    chunk_size = self.cfg.chunk_size,
                    enabled = self.cfg.enabled,
                    "Starting BeaconValidatorsDeriver"
                );
            }
            if !self.cfg.enabled {
                tracing::info!(module, r#type = name, "{label} deriver disabled");
                return Ok(());
            }
            if self.kind == Kind::Phase0Reward {
                let altair = self.altair_epoch()?;
                if altair == 0 {
                    tracing::info!(
                        module,
                        r#type = name,
                        "Phase0 reward deriver idle: the network starts at Altair"
                    );
                    return Ok(());
                }
                tracing::info!(
                    module,
                    r#type = name,
                    altair_epoch = altair,
                    workers = self.cfg.workers.max(1),
                    "Phase0 reward deriver enabled"
                );
            } else {
                tracing::info!(module, r#type = name, "{label} deriver enabled");
            }
        } else {
            tracing::info!(
                module,
                r#type = name,
                enabled = self.cfg.enabled,
                "Starting {name} deriver"
            );
            if !self.cfg.enabled {
                tracing::info!(module, r#type = name, "Deriver disabled");
                return Ok(());
            }
        }
        match self.kind {
            Kind::Phase0Reward => self.iterator.start_until(self.fork, "altair"),
            Kind::AttestationReward => self.iterator.start_early(self.fork, 1),
            _ => self.iterator.start(self.fork),
        }
        .context("failed to start iterator")?;
        steps::run(
            &stop,
            module,
            name,
            || self.next_position(),
            |position| self.step(&output, position),
        )
        .await;
        Ok(())
    }

    fn failed_epoch(&self, epoch: u64, e: anyhow::Error) -> anyhow::Error {
        let (module, _) = identity(self.cannon_type);
        let name = self.type_name();
        if self.kind.logs_failed_epoch() {
            tracing::error!(module, r#type = name, epoch = %epoch, error = format!("{e:#}"), "Failed to process epoch");
        } else {
            tracing::error!(
                module,
                r#type = name,
                error = format!("{e:#}"),
                "Failed to process epoch"
            );
        }
        e
    }

    async fn wait_for_fork(&self) {
        if self.fork == "phase0" {
            return;
        }
        loop {
            let beacon = &self.ctx.beacon;
            let Ok(meta) = beacon.meta() else {
                tracing::error!(error = "spec is not available", "Failed to get spec");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let Some(fork_epoch) = meta.fork_epoch(self.fork) else {
                tracing::error!(
                    error = format!("fork {} not found", self.fork),
                    "unknown activation fork: {}",
                    self.fork
                );
                tokio::time::sleep(beacon.duration_to_next_epoch()).await;
                continue;
            };
            let current = beacon.current_epoch();
            if current >= fork_epoch {
                return;
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            let fork_start = beacon.epoch_start(fork_epoch);
            let sleep = beacon.duration_to_next_epoch();
            let until_fork = i128::from(u64::try_from(fork_start.as_nanos()).unwrap_or(u64::MAX))
                - i128::from(u64::try_from(now.as_nanos()).unwrap_or(u64::MAX));
            tracing::warn!(
                current_epoch = current,
                activation_fork_name = fork_version(self.fork),
                activation_fork_epoch = %fork_epoch,
                estimated_time_until_fork = i64::try_from(until_fork).unwrap_or(i64::MAX),
                check_again_in = u64::try_from(sleep.as_nanos()).unwrap_or(u64::MAX),
                "Deriver required fork is not active yet"
            );
            tokio::time::sleep(sleep).await;
        }
    }

    async fn next_position(&self) -> Result<Position> {
        self.ctx.beacon.synced()?;
        self.iterator.next().await
    }

    async fn step(&self, output: &Output, position: Position) -> Result<()> {
        match self.kind {
            Kind::BeaconSyncCommittee => return self.step_sync_committee(output, &position).await,
            Kind::BeaconValidators => return self.step_validators(output, &position).await,
            Kind::BlockAccessList => return self.step_block_access_list(output, &position).await,
            Kind::Phase0Reward => return self.step_phase0(output, &position).await,
            _ => {}
        }
        let look_ahead = self.kind.look_ahead();
        if look_ahead == LookAhead::BlocksFirst {
            self.look_ahead(&position.look_aheads).await;
        }
        if self.cfg.workers > 1 && position.epochs.len() > 1 {
            futures::stream::iter(position.epochs.clone())
                .map(|epoch| async move {
                    let events = self
                        .process_epoch(epoch)
                        .await
                        .with_context(|| format!("failed to derive epoch {epoch}"))
                        .map_err(|e| self.failed_epoch(epoch, e))?;
                    output.send(events).await.context("failed to send events")
                })
                .buffer_unordered(self.cfg.workers)
                .try_collect::<Vec<()>>()
                .await?;
        } else {
            let mut all = Vec::new();
            for &epoch in &position.epochs {
                let events = self.process_epoch(epoch).await.map_err(|e| {
                    let e = if position.epochs.len() > 1 {
                        anyhow!("failed to derive epoch {epoch}: {e:#}")
                    } else {
                        e
                    };
                    self.failed_epoch(epoch, e)
                })?;
                all.extend(events);
            }
            if look_ahead == LookAhead::Blocks {
                self.look_ahead(&position.look_aheads).await;
            }
            output.send(all).await.context("failed to send events")?;
        }
        self.iterator
            .update_location(position.last_epoch(), position.direction)
            .await
    }

    async fn look_ahead(&self, epochs: &[u64]) {
        let spe = self.ctx.slots_per_epoch();
        for &epoch in epochs {
            for slot in epoch * spe..(epoch + 1) * spe {
                self.ctx.beacon.lazy_load_block(slot).await;
            }
        }
    }

    async fn process_epoch(&self, epoch: u64) -> Result<Vec<DecoratedEvent>> {
        if !self.kind.per_slot() {
            return self.process_epoch_api(epoch).await;
        }
        let spe = self.ctx.slots_per_epoch();
        let mut all = Vec::new();
        for slot in epoch * spe..(epoch + 1) * spe {
            let events = self
                .process_slot(slot)
                .await
                .with_context(|| format!("failed to process slot {slot}"))?;
            all.extend(events);
        }
        Ok(all)
    }

    async fn process_slot(&self, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let block = self
            .ctx
            .beacon
            .get_block(slot, false)
            .await
            .with_context(|| format!("failed to get beacon block for slot {slot}"))?;
        let Some(block) = block else {
            return Ok(Vec::new());
        };
        let ctx = &*self.ctx;
        Ok(match self.kind {
            Kind::BeaconBlock => self.beacon_block_events(&block, slot).await?,
            Kind::AttesterSlashing => block_operations::attester_slashing_events(ctx, &block),
            Kind::ProposerSlashing => block_operations::proposer_slashing_events(ctx, &block)?,
            Kind::VoluntaryExit => block_operations::voluntary_exit_events(ctx, &block)?,
            Kind::Deposit => block_operations::deposit_events(ctx, &block)?,
            Kind::BlsToExecutionChange => block_operations::bls_to_execution_change_events(ctx, &block)?,
            Kind::Withdrawal => withdrawal::withdrawal_events(ctx, &block, slot).await?,
            Kind::Graffiti => graffiti::graffiti_events(ctx, &block),
            Kind::ExecutionRequestDeposit
            | Kind::ExecutionRequestWithdrawal
            | Kind::ExecutionRequestConsolidation => self.execution_requests(ctx, &block, slot).await?,
            Kind::ExecutionTransaction => self.execution_transactions(&block, slot).await?,
            Kind::BlobSidecar => self.blob_sidecars(&block, slot).await?,
            Kind::ElaboratedAttestation => self.elaborated_attestations(&block).await?,
            Kind::SyncAggregate => self.sync_aggregate(&block, slot).await?,
            Kind::BlockReward => self.block_reward(&block, slot).await?,
            Kind::SyncCommitteeReward => self.sync_committee_rewards(&block).await?,
            Kind::PayloadAttestation => gloas::payload_attestations(ctx, &block),
            Kind::ExecutionPayloadBid => gloas::execution_payload_bid(ctx, &block),
            Kind::BuilderDeposit
            | Kind::BuilderExit
            | Kind::BlockAccessListSummary
            | Kind::BlockAccessList => self.envelope_events(&block, slot).await?,
            _ => Vec::new(),
        })
    }

    async fn envelope(&self, slot: u64) -> Result<SharedEnvelope> {
        self.ctx
            .beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .with_context(|| format!("failed to get execution payload envelope for slot {slot}"))
    }

    async fn process_epoch_api(&self, epoch: u64) -> Result<Vec<DecoratedEvent>> {
        if self.kind.gloas_state() {
            return self.gloas_state_events(epoch).await;
        }
        let ctx = &*self.ctx;
        match self.kind {
            Kind::ProposerDuty => proposer_duty::proposer_duty_events(ctx, epoch).await,
            Kind::BeaconCommittee => beacon_committee::beacon_committee_events(ctx, epoch).await,
            Kind::AttestationReward => rewards::attestation_reward_events(ctx, epoch).await,
            Kind::Randao => beacon_state::randao_events(ctx, epoch).await,
            Kind::FinalityCheckpoint => beacon_state::finality_checkpoint_events(ctx, epoch).await,
            Kind::PendingDeposit => beacon_state::pending_deposit_events(ctx, epoch).await,
            Kind::PendingPartialWithdrawal => {
                beacon_state::pending_partial_withdrawal_events(ctx, epoch).await
            }
            Kind::PendingConsolidation => beacon_state::pending_consolidation_events(ctx, epoch).await,
            _ => Ok(Vec::new()),
        }
    }
}

struct PayloadParts<'a> {
    transactions: &'a [types::Transaction<<E as types::EthSpec>::MaxBytesPerTransaction>],
    base_fee: alloy_primitives::U256,
    withdrawals: Option<&'a [types::Withdrawal]>,
}

fn payload_parts(b: &SignedBeaconBlock<E>) -> Option<PayloadParts<'_>> {
    let payload = b
        .message()
        .body()
        .execution_payload()
        .ok()?
        .execution_payload_ref();
    Some(PayloadParts {
        transactions: payload.transactions_bounded().ok()?,
        base_fee: payload.base_fee_per_gas(),
        withdrawals: payload.withdrawals().ok().map(ListRef::as_slice),
    })
}

#[cfg(test)]
pub(super) mod tests {
    use std::sync::atomic::AtomicI64;

    use alloy_consensus::{SignableTransaction, TxEip4844, TxEnvelope, crypto::secp256k1::sign_message};
    use alloy_eips::eip2718::Encodable2718;
    use alloy_primitives::{Address, B256, U256};
    use axum::{
        Json, Router,
        extract::Path,
        http::{StatusCode, header},
        response::IntoResponse,
        routing::get,
    };
    use bls::Signature;
    use serde_json::json;
    use ssz::Encode;
    use types::{
        BeaconBlock, ChainSpec, ExecutionBlockHash, ExecutionPayloadEnvelope, KzgCommitment,
        SignedExecutionPayloadEnvelope, Slot,
    };
    use xatu_proto::xatu::{ClientMeta, client_meta::AdditionalData, decorated_event::Data};

    use super::*;
    use crate::{
        beacon::E,
        config::{BeaconConfig, BlockArchiveConfig, IteratorConfig},
        execution::iterator::tests::{Store, coordinator},
    };

    const SLOT: u64 = 100;

    fn commitments() -> Vec<KzgCommitment> {
        (1..=2).map(|i| KzgCommitment([i; 48])).collect()
    }

    fn blob_transaction() -> Vec<u8> {
        let tx = TxEip4844 {
            chain_id: 7,
            to: Address::repeat_byte(0x22),
            gas_limit: 21_000,
            max_fee_per_gas: 2,
            max_priority_fee_per_gas: 1,
            max_fee_per_blob_gas: 1,
            value: U256::ZERO,
            blob_versioned_hashes: commitments()
                .iter()
                .map(|c| B256::from(c.calculate_versioned_hash().0))
                .collect(),
            ..Default::default()
        };
        let signature = sign_message(B256::repeat_byte(0x11), tx.signature_hash()).unwrap();
        TxEnvelope::from(tx.into_signed(signature)).encoded_2718()
    }

    const PARENT_PAYLOAD: u8 = 1;
    const PAYLOAD: u8 = 2;

    fn block_ssz(spec: &ChainSpec, slot: u64, builds_on: u8, payload: u8) -> Vec<u8> {
        let mut block = BeaconBlock::<E>::empty(spec);
        let BeaconBlock::Gloas(gloas) = &mut block else {
            unreachable!("gloas genesis spec builds a gloas block");
        };
        gloas.slot = Slot::new(slot);
        let bid = &mut gloas.body.signed_execution_payload_bid.message;
        bid.blob_kzg_commitments = commitments().try_into().unwrap();
        bid.parent_block_hash = ExecutionBlockHash::repeat_byte(builds_on);
        bid.block_hash = ExecutionBlockHash::repeat_byte(payload);
        SignedBeaconBlock::from_block(block, Signature::empty()).as_ssz_bytes()
    }

    fn chain(spec: &ChainSpec, next_builds_on: Option<u8>) -> HashMap<u64, Vec<u8>> {
        let mut blocks = HashMap::from([(SLOT, block_ssz(spec, SLOT, PARENT_PAYLOAD, PAYLOAD))]);
        if let Some(builds_on) = next_builds_on {
            blocks.insert(SLOT + 1, block_ssz(spec, SLOT + 1, builds_on, PAYLOAD + 1));
        }
        blocks
    }

    fn envelope_ssz() -> Vec<u8> {
        let mut message = ExecutionPayloadEnvelope::<E>::empty();
        message.payload.transactions = vec![blob_transaction().try_into().unwrap()].try_into().unwrap();
        SignedExecutionPayloadEnvelope {
            message,
            signature: Signature::empty(),
        }
        .as_ssz_bytes()
    }

    fn gloas_spec() -> ChainSpec {
        ForkName::Gloas.make_genesis_spec(ChainSpec::mainnet())
    }

    async fn gloas_node_without_blobs(
        blocks: HashMap<u64, Vec<u8>>,
        network: &str,
    ) -> Arc<crate::beacon::BeaconNode> {
        let blocks = Arc::new(blocks);
        let genesis_time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - (SLOT + 10) * 12;
        let envelope = envelope_ssz();
        let ssz = |bytes: Vec<u8>| {
            (
                [
                    (header::CONTENT_TYPE, "application/octet-stream"),
                    (header::HeaderName::from_static("eth-consensus-version"), "gloas"),
                ],
                bytes,
            )
                .into_response()
        };
        let app = Router::new()
            .route(
                "/eth/v1/config/spec",
                get(|| async {
                    Json(json!({ "data": {
                        "SECONDS_PER_SLOT": "12",
                        "SLOTS_PER_EPOCH": "32",
                        "DEPOSIT_CHAIN_ID": "7",
                        "ALTAIR_FORK_EPOCH": "0",
                        "BELLATRIX_FORK_EPOCH": "0",
                        "CAPELLA_FORK_EPOCH": "0",
                        "DENEB_FORK_EPOCH": "0",
                        "ELECTRA_FORK_EPOCH": "0",
                        "FULU_FORK_EPOCH": "0",
                        "GLOAS_FORK_EPOCH": "0",
                        "MIN_EPOCHS_FOR_DATA_COLUMN_SIDECARS_REQUESTS": "4096",
                    }}))
                }),
            )
            .route(
                "/eth/v1/beacon/genesis",
                get(move || async move {
                    Json(json!({ "data": {
                        "genesis_time": genesis_time.to_string(),
                        "genesis_validators_root": format!("{:?}", types::Hash256::ZERO),
                        "genesis_fork_version": "0x00000000",
                    }}))
                }),
            )
            .route(
                "/eth/v1/node/version",
                get(|| async { Json(json!({ "data": { "version": "Grandine/3.0.0" } })) }),
            )
            .route(
                "/eth/v2/beacon/blocks/{block_id}",
                get(move |Path(block_id): Path<String>| {
                    let block = block_id
                        .parse()
                        .ok()
                        .and_then(|slot: u64| blocks.get(&slot).cloned());
                    async move { block.map_or_else(|| StatusCode::NOT_FOUND.into_response(), ssz) }
                }),
            )
            .route(
                "/eth/v1/beacon/execution_payload_envelopes/{block_id}",
                get(move || {
                    let envelope = envelope.clone();
                    async move { ssz(envelope) }
                }),
            )
            .route(
                "/eth/v1/beacon/blobs/{block_id}",
                get(|| async { Json(json!({ "data": [], "finalized": true })) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let beacon = crate::beacon::BeaconNode::new(
            "mock",
            &BeaconConfig {
                address,
                ..BeaconConfig::default()
            },
            &BlockArchiveConfig::default(),
            network,
        )
        .unwrap();
        beacon.start().await.unwrap();
        beacon
    }

    pub(in crate::derivers) async fn deriver(kind: Kind, cannon_type: CannonType) -> Deriver {
        deriver_on(kind, cannon_type, chain(&gloas_spec(), Some(PAYLOAD)), "mocknet").await
    }

    async fn deriver_on(
        kind: Kind,
        cannon_type: CannonType,
        blocks: HashMap<u64, Vec<u8>>,
        network: &str,
    ) -> Deriver {
        let beacon = gloas_node_without_blobs(blocks, network).await;
        let store = Store(Arc::new(std::sync::Mutex::new(None)));
        let iterator = BackfillingCheckpoint::new(
            cannon_type,
            coordinator(&store).await,
            Arc::clone(&beacon),
            0,
            IteratorConfig::default(),
        );
        let ctx = Ctx::new(beacon, ClientMeta::default(), Arc::new(AtomicI64::new(0)));
        Deriver::new(
            kind,
            cannon_type,
            "gloas",
            DeriverConfig {
                enabled: true,
                workers: 1,
                chunk_size: 1,
                max_rows_per_batch: 1,
                iterator: IteratorConfig::default(),
            },
            iterator,
            Arc::new(ctx),
        )
    }

    fn unavailable(cannon_type: CannonType, reason: &str) -> f64 {
        xatu_common::metrics::gather_text()
            .lines()
            .find(|l| {
                l.starts_with("xatu_cannon_beacon_blobs_unavailable_total{")
                    && l.contains(&format!("type=\"{}\"", cannon_type.as_str_name()))
                    && l.contains("network=\"mocknet\"")
                    && l.contains(&format!("reason=\"{reason}\""))
            })
            .and_then(|l| l.rsplit(' ').next()?.parse().ok())
            .unwrap_or(0.0)
    }

    #[tokio::test]
    async fn gloas_transactions_are_written_with_unknown_blob_sizes_when_the_node_serves_no_blobs() {
        let cannon_type = CannonType::BeaconApiEthV2BeaconBlockExecutionTransaction;
        let deriver = deriver(Kind::ExecutionTransaction, cannon_type).await;

        let events = deriver.process_slot(SLOT).await.unwrap();

        let sizes: Vec<_> = events
            .iter()
            .map(
                |e| match (&e.data, e.meta.as_ref().and_then(|m| m.client.as_ref())) {
                    (Some(Data::EthV2BeaconBlockExecutionTransaction(tx)), Some(client)) => {
                        let Some(AdditionalData::EthV2BeaconBlockExecutionTransaction(extra)) =
                            &client.additional_data
                        else {
                            unreachable!("execution transaction additional data");
                        };
                        (
                            tx.blob_hashes.len(),
                            extra.blob_sidecars_size.clone(),
                            extra.blob_sidecars_empty_size.clone(),
                        )
                    }
                    _ => unreachable!("execution transaction event"),
                },
            )
            .collect();
        assert_eq!(sizes, [(2, String::new(), String::new())]);
        assert_eq!(unavailable(cannon_type, "short"), 1.0);
    }

    #[tokio::test]
    async fn gloas_blob_sidecars_retry_the_slot_and_count_it_when_the_node_serves_no_blobs() {
        let cannon_type = CannonType::BeaconApiEthV1BeaconBlobSidecar;
        let deriver = deriver(Kind::BlobSidecar, cannon_type).await;

        let error = deriver.process_slot(SLOT).await.unwrap_err();

        assert_eq!(
            format!("{error:#}"),
            format!("beacon node returned 0 blobs for 2 commitments at slot {SLOT}")
        );
        assert_eq!(unavailable(cannon_type, "short"), 1.0);
    }

    fn transactions_and_payload_present(events: &[DecoratedEvent]) -> (usize, Option<bool>) {
        let transactions = events
            .iter()
            .filter(|e| matches!(e.data, Some(Data::EthV2BeaconBlockExecutionTransaction(_))))
            .count();
        let payload_present =
            events.iter().find_map(
                |e| match e.meta.as_ref()?.client.as_ref()?.additional_data.as_ref()? {
                    AdditionalData::EthV2BeaconBlockV2(extra) => extra.payload_present.map(|v| v.value),
                    _ => None,
                },
            );
        (transactions, payload_present)
    }

    async fn derive_gloas_slot(next_builds_on: Option<u8>) -> Result<(usize, Option<bool>)> {
        let mut events = Vec::new();
        for (kind, cannon_type) in [
            (
                Kind::ExecutionTransaction,
                CannonType::BeaconApiEthV2BeaconBlockExecutionTransaction,
            ),
            (Kind::BeaconBlock, CannonType::BeaconApiEthV2BeaconBlock),
        ] {
            let blocks = chain(&gloas_spec(), next_builds_on);
            let deriver = deriver_on(kind, cannon_type, blocks, "orphannet").await;
            events.extend(deriver.process_slot(SLOT).await?);
        }
        Ok(transactions_and_payload_present(&events))
    }

    #[tokio::test(start_paused = true)]
    async fn a_gloas_payload_is_canonical_only_when_the_next_bid_builds_on_it() {
        assert_eq!(derive_gloas_slot(Some(PAYLOAD)).await.unwrap(), (1, Some(true)));
        assert_eq!(
            derive_gloas_slot(Some(PARENT_PAYLOAD)).await.unwrap(),
            (0, Some(false))
        );
        let undecided = derive_gloas_slot(None).await.unwrap_err();
        assert!(
            format!("{undecided:#}").contains("whether the chain applied it is undetermined"),
            "{undecided:#}"
        );
    }
}
