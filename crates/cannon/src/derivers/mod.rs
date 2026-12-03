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
use types::SignedBeaconBlock;
use xatu_proto::xatu::{CannonType, DecoratedEvent};

use crate::{
    beacon::{E, SharedEnvelope},
    config::DeriverConfig,
    events::Ctx,
    gloas,
    iterator::BackfillingCheckpoint,
    output::Output,
    phase0::EpochRewards,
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
    match fork {
        "phase0" => 1,
        "altair" => 2,
        "bellatrix" => 3,
        "capella" => 4,
        "deneb" => 5,
        "electra" => 6,
        "fulu" => 7,
        "gloas" => 8,
        _ => 0,
    }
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

    pub(crate) async fn run(self: Arc<Self>, output: Arc<Output>) -> Result<()> {
        self.wait_for_fork().await;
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
        let mut backoff = Duration::from_millis(500);
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            match self.step(&output).await {
                Ok(()) => backoff = Duration::from_millis(500),
                Err(e) => {
                    tracing::warn!(
                        module,
                        r#type = name,
                        error = format!("{e:#}"),
                        next_attempt = u64::try_from(backoff.as_nanos()).unwrap_or(u64::MAX),
                        "Failed to process"
                    );
                    tokio::time::sleep(backoff).await;
                    backoff = backoff.mul_f64(1.5).min(Duration::from_secs(180));
                }
            }
        }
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
            let sleep = if fork_epoch - current > 100_000 {
                beacon.duration_to_next_epoch()
            } else {
                beacon.epoch_start(fork_epoch + 1).saturating_sub(now)
            };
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

    async fn step(&self, output: &Output) -> Result<()> {
        self.ctx.beacon.synced()?;
        let position = self.iterator.next().await?;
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
    macro_rules! parts {
        ($b:expr, $p:ident => $w:expr) => {{
            let $p = &$b.message.body.execution_payload.execution_payload;
            PayloadParts {
                transactions: &$p.transactions[..],
                base_fee: $p.base_fee_per_gas,
                withdrawals: $w,
            }
        }};
    }
    Some(match b {
        SignedBeaconBlock::Bellatrix(b) => parts!(b, p => None),
        SignedBeaconBlock::Capella(b) => parts!(b, p => Some(&p.withdrawals[..])),
        SignedBeaconBlock::Deneb(b) => parts!(b, p => Some(&p.withdrawals[..])),
        SignedBeaconBlock::Electra(b) => parts!(b, p => Some(&p.withdrawals[..])),
        SignedBeaconBlock::Fulu(b) => parts!(b, p => Some(&p.withdrawals[..])),
        _ => return None,
    })
}
