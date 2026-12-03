use std::{collections::HashMap, sync::Arc, time::Duration};

use alloy_consensus::{Transaction as _, TxEnvelope, transaction::SignerRecoverable};
use alloy_eips::{Typed2718, eip2718::Decodable2718};
use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    mixin::{RequestAccept, ResponseOptional},
    types::{Accept, BlockId, StateId, SyncCommitteeByValidatorIndices, ValidatorId},
};
use futures::{StreamExt, TryStreamExt};
use reqwest::header::CONTENT_TYPE;
use ssz::Encode;
use tokio::sync::Mutex;
use tree_hash::TreeHash;
use types::{AttestationRef, AttesterSlashingRef, Epoch, SignedBeaconBlock, Slot};
use xatu_proto::xatu::{
    self as x, CannonType, DecoratedEvent,
    client_meta::{self as cm, AdditionalData as AD},
    decorated_event::Data as D,
    eth::{v1, v2},
    event::Name,
};

use crate::{
    beacon::{Block, E, SharedEnvelope, err, gloas_bid, is_status},
    config::DeriverConfig,
    convert::{
        address, event_block_v2, execution_requests, gloas_execution_requests, gloas_withdrawals, root,
        ssz_hex, withdrawals,
    },
    events::Ctx,
    gloas,
    iterator::{BackfillingCheckpoint, Direction, Position},
    output::Output,
    phase0::{self, EpochRewards},
    util::{boolv, count_consecutive_empty_bytes, hex0x, i64v, kzg_to_versioned_hash, u32v, u64v},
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

type BlobSizes = HashMap<[u8; 32], (usize, usize)>;

struct GloasBlob {
    blob: Vec<u8>,
    commitment: types::KzgCommitment,
}

// A block can commit to the same blob more than once, and some beacon nodes (Teku) return such a blob
// once, so when the counts differ each returned blob's commitment is computed and matched.
fn blobs_by_commitment(commitments: &[types::KzgCommitment], blobs: Vec<Vec<u8>>) -> Result<Vec<GloasBlob>> {
    if blobs.len() == commitments.len() {
        return Ok(blobs
            .into_iter()
            .zip(commitments)
            .map(|(blob, commitment)| GloasBlob {
                blob,
                commitment: *commitment,
            })
            .collect());
    }
    let returned = blobs.len();
    let mut by_commitment = HashMap::with_capacity(returned);
    for blob in blobs {
        let bytes: &[u8; kzg::BYTES_PER_BLOB] = blob
            .as_slice()
            .try_into()
            .map_err(|_| anyhow!("beacon node returned a blob of {} bytes", blob.len()))?;
        let commitment = kzg_settings()?
            .blob_to_kzg_commitment(bytes)
            .map_err(|e| anyhow!("failed to compute blob kzg commitment: {e:?}"))?;
        by_commitment.insert(commitment, blob);
    }
    commitments
        .iter()
        .enumerate()
        .map(|(i, commitment)| {
            let blob = by_commitment.get(commitment).ok_or_else(|| {
                anyhow!(
                    "beacon node returned {returned} blobs for {} commitments, none for commitment {i}",
                    commitments.len()
                )
            })?;
            Ok(GloasBlob {
                blob: blob.clone(),
                commitment: *commitment,
            })
        })
        .collect()
}

fn kzg_settings() -> Result<&'static kzg::Kzg> {
    static KZG: std::sync::LazyLock<std::result::Result<kzg::Kzg, String>> = std::sync::LazyLock::new(|| {
        kzg::Kzg::new_from_trusted_setup_no_precomp(kzg::trusted_setup::TRUSTED_SETUP_BYTES)
            .map_err(|e| format!("{e:?}"))
    });
    KZG.as_ref()
        .map_err(|e| anyhow!("failed to load the kzg trusted setup: {e}"))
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

#[derive(Debug)]
struct EpochError {
    epoch: u64,
    err: anyhow::Error,
}

impl std::fmt::Display for EpochError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "failed to derive epoch {}: {:#}", self.epoch, self.err)
    }
}

impl std::error::Error for EpochError {}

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
        let b = &block.block;
        let id = || ctx.block_identifier(&block);
        Ok(match self.kind {
            Kind::BeaconBlock => {
                let payload_present = if b.fork_name_unchecked().gloas_enabled() {
                    let envelope: SharedEnvelope = self.envelope(slot).await?;
                    Some(envelope.is_some())
                } else {
                    None
                };
                vec![beacon_block(ctx, &block, payload_present)?]
            }
            Kind::AttesterSlashing => attester_slashings(b)
                .into_iter()
                .map(|s| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockAttesterSlashing,
                        D::EthV2BeaconBlockAttesterSlashing(s),
                        AD::EthV2BeaconBlockAttesterSlashing(
                            cm::AdditionalEthV2BeaconBlockAttesterSlashingData { block: Some(id()) },
                        ),
                    )
                })
                .collect(),
            Kind::ProposerSlashing => proposer_slashings(b)?
                .into_iter()
                .map(|s| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockProposerSlashing,
                        D::EthV2BeaconBlockProposerSlashing(s),
                        AD::EthV2BeaconBlockProposerSlashing(
                            cm::AdditionalEthV2BeaconBlockProposerSlashingData { block: Some(id()) },
                        ),
                    )
                })
                .collect(),
            Kind::VoluntaryExit => voluntary_exits(b)?
                .into_iter()
                .map(|e| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockVoluntaryExit,
                        D::EthV2BeaconBlockVoluntaryExit(e),
                        AD::EthV2BeaconBlockVoluntaryExit(cm::AdditionalEthV2BeaconBlockVoluntaryExitData {
                            block: Some(id()),
                        }),
                    )
                })
                .collect(),
            Kind::Deposit => deposits(b)?
                .into_iter()
                .map(|d| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockDeposit,
                        D::EthV2BeaconBlockDeposit(d),
                        AD::EthV2BeaconBlockDeposit(cm::AdditionalEthV2BeaconBlockDepositData {
                            block: Some(id()),
                        }),
                    )
                })
                .collect(),
            Kind::BlsToExecutionChange => bls_changes(b)?
                .into_iter()
                .map(|c| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockBlsToExecutionChange,
                        D::EthV2BeaconBlockBlsToExecutionChange(c),
                        AD::EthV2BeaconBlockBlsToExecutionChange(
                            cm::AdditionalEthV2BeaconBlockBlsToExecutionChangeData { block: Some(id()) },
                        ),
                    )
                })
                .collect(),
            Kind::Withdrawal => {
                let ws = if b.fork_name_unchecked().gloas_enabled() {
                    ctx.beacon
                        .execution_payload_envelope(&slot.to_string())
                        .await
                        .with_context(|| {
                            format!("failed to fetch execution payload envelope for slot {slot}")
                        })
                        .context("failed to get withdrawals")?
                        .map_or_else(Vec::new, |e| gloas_withdrawals(&e.message.payload.withdrawals))
                } else {
                    withdrawals(
                        payload_parts(b)
                            .and_then(|p| p.withdrawals)
                            .ok_or_else(|| anyhow!("failed to obtain withdrawals"))
                            .context("failed to get withdrawals")?,
                    )
                };
                ws.into_iter()
                    .map(|w| {
                        ctx.event(
                            Name::BeaconApiEthV2BeaconBlockWithdrawal,
                            D::EthV2BeaconBlockWithdrawal(w),
                            AD::EthV2BeaconBlockWithdrawal(cm::AdditionalEthV2BeaconBlockWithdrawalData {
                                block: Some(id()),
                            }),
                        )
                    })
                    .collect()
            }
            Kind::Graffiti => vec![ctx.event(
                Name::BeaconApiEthV2BeaconBlockGraffiti,
                D::EthV2BeaconBlockGraffiti(x::BeaconBlockGraffitiData {
                    proposer_index: u64v(b.message().proposer_index()),
                    graffiti: hex0x(&b.message().body().graffiti().0),
                }),
                AD::EthV2BeaconBlockGraffiti(cm::AdditionalEthV2BeaconBlockGraffitiData {
                    block: Some(id()),
                }),
            )],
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

    async fn envelope_events(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        if !block.block.fork_name_unchecked().gloas_enabled() {
            return Ok(Vec::new());
        }
        let ctx = &*self.ctx;
        let id = ctx.block_identifier(block);
        let Some(envelope) = ctx
            .beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .with_context(|| format!("failed to get execution payload envelope for slot {slot}"))?
        else {
            return Ok(Vec::new());
        };
        Ok(match self.kind {
            Kind::BuilderDeposit => gloas::builder_deposits(ctx, &id, &envelope),
            Kind::BuilderExit => gloas::builder_exits(ctx, &id, &envelope),
            Kind::BlockAccessListSummary => gloas::access_list_summary(ctx, &id, slot, &envelope)?,
            _ => gloas::access_list(ctx, &id, &envelope),
        })
    }

    async fn step_block_access_list(&self, output: &Output, position: &Position) -> Result<()> {
        self.look_ahead(&position.look_aheads).await;
        let epoch = position.next;
        self.stream_access_list(output, epoch)
            .await
            .map_err(|e| self.failed_epoch(epoch, e))?;
        self.iterator
            .update_location(position.next, position.direction)
            .await?;
        *self.bal_resume.lock().await = None;
        Ok(())
    }

    async fn stream_access_list(&self, output: &Output, epoch: u64) -> Result<()> {
        let spe = self.ctx.slots_per_epoch();
        let (first, end) = (epoch * spe, (epoch + 1) * spe);
        let max = self.cfg.max_rows_per_batch.max(1);
        let start = match *self.bal_resume.lock().await {
            Some((e, slot)) if e == epoch && slot > first => slot.min(end),
            _ => first,
        };
        let mut pending = Vec::new();
        for slot in start..end {
            let events = self
                .process_slot(slot)
                .await
                .with_context(|| format!("failed to process slot {slot}"))?;
            if !pending.is_empty() && pending.len() + events.len() > max {
                self.flush_access_list(output, &mut pending, epoch, slot).await?;
            }
            pending.extend(events);
            if pending.len() >= max {
                self.flush_access_list(output, &mut pending, epoch, slot + 1)
                    .await?;
            }
        }
        self.flush_access_list(output, &mut pending, epoch, end).await
    }

    async fn flush_access_list(
        &self,
        output: &Output,
        pending: &mut Vec<DecoratedEvent>,
        epoch: u64,
        through: u64,
    ) -> Result<()> {
        let max = self.cfg.max_rows_per_batch.max(1);
        let mut events = std::mem::take(pending);
        while !events.is_empty() {
            let rest = events.split_off(max.min(events.len()));
            tracing::debug!(rows = events.len(), "Sending BAL batch");
            output.send(events).await.context("failed to send events")?;
            events = rest;
        }
        *self.bal_resume.lock().await = Some((epoch, through));
        Ok(())
    }

    fn altair_epoch(&self) -> Result<u64> {
        self.ctx
            .beacon
            .meta()
            .context("failed to obtain spec")?
            .fork_epoch("altair")
            .ok_or_else(|| anyhow!("failed to get the altair fork epoch"))
    }

    async fn step_phase0(&self, output: &Output, position: &Position) -> Result<()> {
        self.look_ahead(&position.look_aheads).await;
        if let Err(e) = self.phase0_batch(output, &position.epochs).await {
            let epoch = e.downcast_ref::<EpochError>().map_or(position.next, |x| x.epoch);
            return Err(self.failed_epoch(epoch, e));
        }
        self.iterator
            .update_location(position.last_epoch(), position.direction)
            .await
    }

    async fn phase0_batch(&self, output: &Output, epochs: &[u64]) -> Result<()> {
        let altair = self.altair_epoch()?;
        let (Some(&lo), Some(&hi)) = (epochs.iter().min(), epochs.iter().max()) else {
            bail!("no epochs to derive");
        };
        if hi >= altair {
            bail!("epoch {hi} is not before altair (epoch {altair})");
        }
        let workers = self.cfg.workers.max(1);
        let mut states = HashMap::new();
        let mut missing = Vec::new();
        {
            let cache = self.phase0_states.lock().await;
            for epoch in phase0::states_for(epochs, altair) {
                match cache.get(&epoch) {
                    Some(r) => {
                        states.insert(epoch, Arc::clone(r));
                    }
                    None => missing.push(epoch),
                }
            }
        }
        let loaded: Vec<(u64, Arc<EpochRewards>)> =
            futures::stream::iter(missing)
                .map(|epoch| async move {
                    Ok::<_, anyhow::Error>((epoch, Arc::new(self.load_phase0(epoch).await?)))
                })
                .buffer_unordered(workers)
                .try_collect()
                .await?;
        states.extend(loaded);
        *self.phase0_states.lock().await = [lo.checked_sub(1), Some(lo), Some(hi), hi.checked_add(1)]
            .into_iter()
            .flatten()
            .filter_map(|e| states.get(&e).map(|r| (e, Arc::clone(r))))
            .collect();
        let states = &states;
        futures::stream::iter(epochs.iter().copied())
            .map(|epoch| async move {
                let previous = epoch.checked_sub(1).and_then(|p| states.get(&p));
                let next = if epoch + 1 < altair {
                    states.get(&(epoch + 1))
                } else {
                    None
                };
                self.emit_phase0(output, epoch, previous, states.get(&epoch), next)
                    .await
                    .map_err(|err| anyhow::Error::new(EpochError { epoch, err }))
            })
            .buffer_unordered(workers)
            .try_collect::<Vec<()>>()
            .await?;
        Ok(())
    }

    async fn load_phase0(&self, state_epoch: u64) -> Result<EpochRewards> {
        let slot = (state_epoch + 1) * self.ctx.slots_per_epoch() - 1;
        let load = async {
            let mut state = self.ctx.beacon.phase0_state(&slot.to_string()).await?;
            let spec = Arc::clone(&self.ctx.beacon.meta()?.spec);
            tokio::task::spawn_blocking(move || phase0::rewards_at(&mut state, slot, &spec)).await?
        };
        load.await
            .map_err(|e| anyhow!("failed to compute rewards from the state at slot {slot}: {e:#}"))
    }

    async fn emit_phase0(
        &self,
        output: &Output,
        epoch: u64,
        previous: Option<&Arc<EpochRewards>>,
        current: Option<&Arc<EpochRewards>>,
        next: Option<&Arc<EpochRewards>>,
    ) -> Result<()> {
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        let current = current.ok_or_else(|| anyhow!("no rewards loaded for epoch {epoch}"))?;
        let mut blocks = Vec::new();
        for slot in epoch * spe..(epoch + 1) * spe {
            let block = ctx
                .beacon
                .get_block(slot, false)
                .await
                .with_context(|| format!("failed to get beacon block for slot {slot}"))?;
            let Some(block) = block else { continue };
            let fork = block.block.fork_name_unchecked();
            if fork != types::ForkName::Base {
                bail!("block at slot {slot} is {fork}, expected phase0");
            }
            blocks.push(block);
        }
        let refs: Vec<&SignedBeaconBlock<E>> = blocks.iter().map(|b| &b.block).collect();
        let rewards = phase0::block_rewards(
            &refs,
            spe,
            previous.map(AsRef::as_ref),
            current,
            next.map(AsRef::as_ref),
        )
        .map_err(|e| anyhow!("failed to compute block rewards for epoch {epoch}: {e:#}"))?;
        let mut events = Vec::with_capacity(rewards.len());
        for (reward, block) in rewards.iter().zip(&blocks) {
            events.push(ctx.event(
                Name::BeaconApiEthV1BeaconPhase0BlockReward,
                D::EthV1BeaconPhase0BlockReward(x::BlockRewardData {
                    proposer_index: u64v(reward.proposer_index),
                    total: u64v(reward.total()),
                    attestations: u64v(reward.attestations),
                    sync_aggregate: None,
                    proposer_slashings: u64v(reward.proposer_slashings),
                    attester_slashings: u64v(reward.attester_slashings),
                }),
                AD::EthV1BeaconPhase0BlockReward(cm::AdditionalEthV1BeaconBlockRewardData {
                    block: Some(ctx.block_identifier(block)),
                }),
            ));
        }
        if let Some(next) = next {
            let extra = cm::AdditionalEthV1BeaconAttestationRewardData {
                state_id: ((epoch + 2) * spe - 1).to_string(),
                epoch: ctx.epoch_v2(epoch),
            };
            for r in &next.attesters {
                events.push(ctx.event(
                    Name::BeaconApiEthV1BeaconPhase0AttestationReward,
                    D::EthV1BeaconPhase0AttestationReward(x::AttestationRewardData {
                        validator_index: u64v(r.validator_index),
                        head: i64v(r.head),
                        target: i64v(r.target),
                        source: i64v(r.source),
                        inclusion_delay: u64v(r.inclusion_delay),
                        inactivity: i64v(r.inactivity),
                    }),
                    AD::EthV1BeaconPhase0AttestationReward(extra.clone()),
                ));
            }
        }
        output
            .send(events)
            .await
            .with_context(|| format!("failed to send events for epoch {epoch}"))
    }

    async fn gloas_state_events(&self, epoch: u64) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        let boundary = epoch * spe;
        let state_id = boundary.to_string();
        let state = ctx
            .beacon
            .gloas_epoch_state(&state_id)
            .await
            .context("failed to fetch beacon state")?;
        if state.slot != boundary {
            bail!(
                "beacon state {state_id} is at slot {}, expected {boundary}",
                state.slot
            );
        }
        let fork_epoch = ctx
            .beacon
            .meta()?
            .fork_epoch("gloas")
            .ok_or_else(|| anyhow!("failed to get gloas fork epoch"))?;
        let input = gloas::StateInput {
            epoch,
            state_id: &state_id,
            state: &state,
            slots_per_epoch: spe,
            fork_epoch,
        };
        Ok(match self.kind {
            Kind::PtcMember => gloas::ptc_members(ctx, &input)?,
            Kind::StateBuilder => gloas::builders(ctx, &input),
            Kind::BuilderPendingPayment => gloas::builder_pending_payments(ctx, &input)?,
            Kind::BuilderPendingWithdrawal => gloas::builder_pending_withdrawals(ctx, &input),
            _ => gloas::payload_availability(ctx, &input)?,
        })
    }

    async fn envelope(&self, slot: u64) -> Result<SharedEnvelope> {
        self.ctx
            .beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .with_context(|| format!("failed to get execution payload envelope for slot {slot}"))
    }

    async fn execution_requests(&self, ctx: &Ctx, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let requests = if block.block.fork_name_unchecked().gloas_enabled() {
            let what = match self.kind {
                Kind::ExecutionRequestDeposit => "failed to get execution request deposits",
                Kind::ExecutionRequestWithdrawal => "failed to get execution request withdrawals",
                _ => "failed to get consolidations",
            };
            match self.envelope(slot).await.context(what)? {
                Some(e) => gloas_execution_requests(&e.message.execution_requests),
                None => return Ok(Vec::new()),
            }
        } else {
            match block.block.message().body().execution_requests() {
                Ok(r) => execution_requests(r),
                Err(_) => return Ok(Vec::new()),
            }
        };
        let id = ctx.block_identifier(block);
        Ok(match self.kind {
            Kind::ExecutionRequestDeposit => requests
                .deposits
                .into_iter()
                .enumerate()
                .map(|(i, d)| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockExecutionRequestDeposit,
                        D::EthV2BeaconBlockExecutionRequestDeposit(d),
                        AD::EthV2BeaconBlockExecutionRequestDeposit(
                            cm::AdditionalEthV2BeaconBlockExecutionRequestDepositData {
                                block: Some(id.clone()),
                                position_in_block: u64v(i as u64),
                            },
                        ),
                    )
                })
                .collect(),
            Kind::ExecutionRequestWithdrawal => requests
                .withdrawals
                .into_iter()
                .enumerate()
                .map(|(i, w)| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockExecutionRequestWithdrawal,
                        D::EthV2BeaconBlockExecutionRequestWithdrawal(w),
                        AD::EthV2BeaconBlockExecutionRequestWithdrawal(
                            cm::AdditionalEthV2BeaconBlockExecutionRequestWithdrawalData {
                                block: Some(id.clone()),
                                position_in_block: u64v(i as u64),
                            },
                        ),
                    )
                })
                .collect(),
            _ => requests
                .consolidations
                .into_iter()
                .enumerate()
                .map(|(i, c)| {
                    ctx.event(
                        Name::BeaconApiEthV2BeaconBlockExecutionRequestConsolidation,
                        D::EthV2BeaconBlockExecutionRequestConsolidation(c),
                        AD::EthV2BeaconBlockExecutionRequestConsolidation(
                            cm::AdditionalEthV2BeaconBlockExecutionRequestConsolidationData {
                                block: Some(id.clone()),
                                position_in_block: u64v(i as u64),
                            },
                        ),
                    )
                })
                .collect(),
        })
    }

    async fn fetch_blob_sidecars(
        &self,
        slot: u64,
    ) -> std::result::Result<Option<types::BlobSidecarList<E>>, eth2::Error> {
        let spec = match self.ctx.beacon.meta() {
            Ok(m) => Arc::clone(&m.spec),
            Err(_) => Arc::new(types::ChainSpec::mainnet()),
        };
        let client = &self.ctx.beacon.client;
        let block = BlockId::Slot(Slot::new(slot));
        let ssz = client
            .get_response(client.get_blob_sidecars_path(block)?, |b| b.accept(Accept::Ssz))
            .await
            .optional()?;
        let Some(response) = ssz else {
            return Ok(None);
        };
        if response
            .headers()
            .get(CONTENT_TYPE)
            .is_some_and(|v| v.as_bytes().starts_with(b"application/octet-stream"))
        {
            let max = spec.max_blobs_per_block_within_fork(spec.fork_name_at_slot::<E>(Slot::new(slot)));
            let bytes = response.bytes().await?;
            return types::BlobSidecarList::<E>::from_ssz_bytes(&bytes, max as usize)
                .map(Some)
                .map_err(eth2::Error::InvalidSsz);
        }
        client
            .get_blob_sidecars::<E>(block, None, &spec)
            .await
            .map(|r| r.map(eth2::BeaconResponse::into_data))
    }

    // Beacon nodes do not serve blob sidecars from Gloas, so blobs are rebuilt from the blobs endpoint and
    // the bid's commitments.
    async fn gloas_blobs(
        &self,
        block: &Block,
        slot: u64,
    ) -> Result<std::result::Result<Vec<GloasBlob>, eth2::Error>> {
        let bid = gloas_bid(&block.block).context("failed to read execution payload bid")?;
        let commitments = &bid.blob_kzg_commitments;
        if commitments.is_empty() {
            return Ok(Ok(Vec::new()));
        }
        let envelope = self
            .ctx
            .beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .context("failed to get execution payload envelope")?;
        if envelope.is_none() {
            return Ok(Ok(Vec::new()));
        }
        let blobs = match self.ctx.beacon.blobs(&slot.to_string()).await {
            Ok(b) => b,
            Err(e) => return Ok(Err(e)),
        };
        blobs_by_commitment(commitments, blobs).map(Ok)
    }

    async fn gloas_blob_sidecars(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let blobs = match self.gloas_blobs(block, slot).await {
            Ok(Ok(b)) => b,
            Ok(Err(e)) if is_status(&e, &[404]) => return Ok(Vec::new()),
            Ok(Err(e)) if is_status(&e, &[503]) => bail!("beacon node is syncing"),
            Ok(Err(e)) => {
                return Err(err(e))
                    .with_context(|| format!("failed to get beacon blob sidecars for slot {slot}"));
            }
            Err(e) => {
                return Err(e).with_context(|| format!("failed to get beacon blob sidecars for slot {slot}"));
            }
        };
        let ctx = &*self.ctx;
        let message = block.block.message();
        Ok(blobs
            .iter()
            .enumerate()
            .map(|(index, b)| {
                ctx.event(
                    Name::BeaconApiEthV1BeaconBlobSidecar,
                    D::EthV1BeaconBlockBlobSidecar(v1::BlobSidecar {
                        slot: u64v(slot),
                        blob: hex0x(&b.blob),
                        index: u64v(index as u64),
                        block_root: root(&block.root),
                        block_parent_root: root(&message.parent_root()),
                        proposer_index: u64v(message.proposer_index()),
                        kzg_commitment: ssz_hex(&b.commitment),
                        kzg_proof: hex0x(&[0u8; 48]),
                    }),
                    AD::EthV1BeaconBlobSidecar(cm::AdditionalEthV1BeaconBlobSidecarData {
                        epoch: ctx.epoch_v2(slot / ctx.slots_per_epoch()),
                        slot: ctx.slot_v2(slot),
                        data_size: u64v(b.blob.len() as u64),
                        versioned_hash: hex0x(&kzg_to_versioned_hash(&b.commitment.as_ssz_bytes())),
                        data_empty_size: u64v(count_consecutive_empty_bytes(&b.blob, 4) as u64),
                    }),
                )
            })
            .collect())
    }

    async fn blob_sidecars(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        if block.block.fork_name_unchecked().gloas_enabled() {
            return self.gloas_blob_sidecars(block, slot).await;
        }
        let sidecars = match self.fetch_blob_sidecars(slot).await {
            Ok(Some(s)) => s,
            Ok(None) => return self.no_blob_sidecars(block, slot, anyhow!("blob sidecars not found")),
            Err(e) if is_status(&e, &[404]) => return self.no_blob_sidecars(block, slot, err(e)),
            Err(e) if is_status(&e, &[503]) => bail!("beacon node is syncing"),
            Err(e) => {
                return Err(err(e))
                    .with_context(|| format!("failed to get beacon blob sidecars for slot {slot}"));
            }
        };
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        Ok(sidecars
            .iter()
            .map(|s| {
                let header = &s.signed_block_header.message;
                let slot = header.slot.as_u64();
                let blob = &s.blob[..];
                ctx.event(
                    Name::BeaconApiEthV1BeaconBlobSidecar,
                    D::EthV1BeaconBlockBlobSidecar(v1::BlobSidecar {
                        slot: u64v(slot),
                        blob: hex0x(blob),
                        index: u64v(s.index),
                        block_root: root(&header.tree_hash_root()),
                        block_parent_root: root(&header.parent_root),
                        proposer_index: u64v(header.proposer_index),
                        kzg_commitment: ssz_hex(&s.kzg_commitment),
                        kzg_proof: ssz_hex(&s.kzg_proof),
                    }),
                    AD::EthV1BeaconBlobSidecar(cm::AdditionalEthV1BeaconBlobSidecarData {
                        epoch: ctx.epoch_v2(slot / spe),
                        slot: ctx.slot_v2(slot),
                        data_size: u64v(blob.len() as u64),
                        versioned_hash: hex0x(&kzg_to_versioned_hash(&s.kzg_commitment.as_ssz_bytes())),
                        data_empty_size: u64v(count_consecutive_empty_bytes(blob, 4) as u64),
                    }),
                )
            })
            .collect())
    }

    fn blobs_retained(&self, block: &Block, slot: u64) -> Result<bool> {
        let meta = self.ctx.beacon.meta()?;
        let key = if block.block.fork_name_unchecked().fulu_enabled() {
            "MIN_EPOCHS_FOR_DATA_COLUMN_SIDECARS_REQUESTS"
        } else {
            "MIN_EPOCHS_FOR_BLOB_SIDECARS_REQUESTS"
        };
        let window = meta.spec_u64(key).ok_or_else(|| anyhow!("spec has no {key}"))?;
        let epoch = slot / meta.slots_per_epoch;
        Ok(epoch + window >= self.ctx.beacon.current_epoch())
    }

    fn no_blob_sidecars(
        &self,
        block: &Block,
        slot: u64,
        cause: anyhow::Error,
    ) -> Result<Vec<DecoratedEvent>> {
        let commitments = match block.block.message().body().blob_kzg_commitments() {
            Ok(c) => c.len(),
            Err(_) => 0,
        };
        if commitments == 0 || !self.blobs_retained(block, slot)? {
            return Ok(Vec::new());
        }
        Err(cause).with_context(|| {
            format!(
                "failed to get beacon blob sidecars for slot {slot}: block has {commitments} blob commitments"
            )
        })
    }

    async fn resolve_blob_sizes(&self, block: &Block, slot: u64) -> Result<Option<BlobSizes>> {
        let fork = block.block.fork_name_unchecked();
        if !fork.deneb_enabled() {
            return Ok(Some(HashMap::new()));
        }
        if fork.gloas_enabled() {
            return Ok(match self.gloas_blobs(block, slot).await {
                Ok(Ok(blobs)) => Some(
                    blobs
                        .iter()
                        .map(|b| {
                            (
                                kzg_to_versioned_hash(&b.commitment.as_ssz_bytes()),
                                (b.blob.len(), count_consecutive_empty_bytes(&b.blob, 4)),
                            )
                        })
                        .collect(),
                ),
                _ => None,
            });
        }
        let commitments = match block.block.message().body().blob_kzg_commitments() {
            Ok(c) => c.len(),
            Err(_) => 0,
        };
        let unavailable_if_pruned = |cause: anyhow::Error| -> Result<Option<BlobSizes>> {
            match self.blobs_retained(block, slot) {
                Err(e) => Err(anyhow!("{cause}: {e}")),
                Ok(true) => Err(cause),
                Ok(false) => Ok(None),
            }
        };
        let sidecars = match self.fetch_blob_sidecars(slot).await {
            Ok(Some(s)) => s,
            Ok(None) => return unavailable_if_pruned(anyhow!("blob sidecars not found")),
            Err(e) if is_status(&e, &[400, 404]) => return unavailable_if_pruned(err(e)),
            Err(e) => {
                return Err(err(e))
                    .with_context(|| format!("failed to get beacon block blob sidecars for slot {slot}"));
            }
        };
        if sidecars.len() < commitments {
            return unavailable_if_pruned(anyhow!(
                "beacon node returned {} blob sidecars for {commitments} commitments",
                sidecars.len()
            ));
        }
        Ok(Some(
            sidecars
                .iter()
                .map(|s| {
                    (
                        kzg_to_versioned_hash(&s.kzg_commitment.as_ssz_bytes()),
                        (s.blob.len(), count_consecutive_empty_bytes(&s.blob[..], 4)),
                    )
                })
                .collect(),
        ))
    }

    async fn execution_transactions(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let id = ctx.block_identifier(block);
        let sizes = self.resolve_blob_sizes(block, slot).await?;
        let envelope = if block.block.fork_name_unchecked().gloas_enabled() {
            match self.envelope(slot).await? {
                Some(e) => Some(e),
                None => return Ok(Vec::new()),
            }
        } else {
            None
        };
        let chain_id = ctx.beacon.meta()?.deposit_chain_id;
        if chain_id == 0 {
            bail!("failed to get chain ID from beacon node metadata");
        }
        let (transactions, base_fee): (Vec<&[u8]>, _) = if let Some(e) = &envelope {
            let p = &e.message.payload;
            (
                p.transactions.iter().map(|t| &t[..]).collect(),
                p.base_fee_per_gas,
            )
        } else {
            let p =
                payload_parts(&block.block).ok_or_else(|| anyhow!("failed to get execution transactions"))?;
            (p.transactions.iter().map(|t| &t[..]).collect(), p.base_fee)
        };
        let mut events = Vec::new();
        for (index, raw) in transactions.into_iter().enumerate() {
            let tx = TxEnvelope::decode_2718(&mut &raw[..])
                .map_err(|e| anyhow!("failed to unmarshal transaction: {e}"))?;
            let from = tx
                .recover_signer()
                .map_err(|e| anyhow!("failed to get transaction sender: {e}"))?;
            let ty = tx.ty();
            let gas_price: alloy_primitives::U256 = match ty {
                0 | 1 => alloy_primitives::U256::from(tx.gas_price().unwrap_or_default()),
                2..=4 => {
                    let tip = alloy_primitives::U256::from(tx.max_priority_fee_per_gas().unwrap_or_default());
                    let cap = alloy_primitives::U256::from(tx.max_fee_per_gas());
                    (base_fee + tip).min(cap)
                }
                other => bail!("failed to get transaction gas price: unknown transaction type: {other}"),
            };
            let tip_cap = tx
                .max_priority_fee_per_gas()
                .unwrap_or_else(|| tx.max_fee_per_gas());
            let mut t = v1::Transaction {
                nonce: u64v(tx.nonce()),
                gas: u64v(tx.gas_limit()),
                gas_price: gas_price.to_string(),
                gas_tip_cap: tip_cap.to_string(),
                gas_fee_cap: tx.max_fee_per_gas().to_string(),
                to: tx.to().map_or_else(String::new, |a| a.to_checksum(None)),
                from: from.to_checksum(None),
                value: tx.value().to_string(),
                input: alloy_primitives::hex::encode(tx.input()),
                hash: hex0x(tx.tx_hash().as_slice()),
                chain_id: chain_id.to_string(),
                r#type: u32v(u32::from(ty)),
                ..Default::default()
            };
            let (mut size, mut empty) = ("0".to_string(), "0".to_string());
            if ty == 3 {
                let hashes = tx.blob_versioned_hashes().unwrap_or_default();
                if hashes.is_empty() {
                    tracing::warn!(transaction = %hex0x(tx.tx_hash().as_slice()), "no versioned hashes for type 3 transaction");
                }
                let mut total = 0;
                let mut total_empty = 0;
                let mut missing = false;
                for h in hashes {
                    match sizes.as_ref().and_then(|s| s.get(&h.0)) {
                        Some((s, e)) => {
                            total += s;
                            total_empty += e;
                        }
                        None => missing = true,
                    }
                }
                if missing {
                    size = String::new();
                    empty = String::new();
                } else {
                    size = total.to_string();
                    empty = total_empty.to_string();
                }
                t.blob_gas = u64v(hashes.len() as u64 * 131_072);
                t.blob_gas_fee_cap = tx.max_fee_per_blob_gas().unwrap_or_default().to_string();
                t.blob_hashes = hashes.iter().map(|h| hex0x(h.as_slice())).collect();
            }
            if ty == 4 {
                t.authorization_list = tx
                    .authorization_list()
                    .unwrap_or_default()
                    .iter()
                    .map(|a| v1::SetCodeAuthorization {
                        chain_id: a.chain_id().to_string(),
                        address: a.address().to_checksum(None),
                        nonce: u64v(a.nonce()),
                        authority: a
                            .recover_authority()
                            .map_or_else(|_| String::new(), |x| x.to_checksum(None)),
                    })
                    .collect();
            }
            events.push(ctx.event(
                Name::BeaconApiEthV2BeaconBlockExecutionTransaction,
                D::EthV2BeaconBlockExecutionTransaction(t),
                AD::EthV2BeaconBlockExecutionTransaction(
                    cm::AdditionalEthV2BeaconBlockExecutionTransactionData {
                        block: Some(id.clone()),
                        position_in_block: u64v(index as u64),
                        size: raw.len().to_string(),
                        call_data_size: tx.input().len().to_string(),
                        blob_sidecars_size: size,
                        blob_sidecars_empty_size: empty,
                    },
                ),
            ));
        }
        Ok(events)
    }

    async fn elaborated_attestations(&self, block: &Block) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let beacon = &ctx.beacon;
        let spe = ctx.slots_per_epoch();
        let id = ctx.block_identifier(block);
        let mut events = Vec::new();
        let attestations: Vec<AttestationRef<'_, E>> = block.block.message().body().attestations().collect();
        for (position, attestation) in attestations.into_iter().enumerate() {
            let data = attestation.data();
            let slot = data.slot.as_u64();
            let epoch = slot / spe;
            let signature = ssz_hex(attestation.signature());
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
            let (committee_bits, payload_present) = match attestation {
                AttestationRef::Base(_) => (None, None),
                AttestationRef::Electra(a) => (Some(&a.committee_bits), None),
                AttestationRef::Gloas(a) => (Some(&a.committee_bits), Some(data.index == 1)),
            };
            let aggregation_bit = |i: usize| match attestation {
                AttestationRef::Base(a) => a.aggregation_bits.get(i).unwrap_or(false),
                AttestationRef::Electra(a) => a.aggregation_bits.get(i).unwrap_or(false),
                AttestationRef::Gloas(a) => a.aggregation_bits.get(i).unwrap_or(false),
            };
            match (attestation, committee_bits) {
                (AttestationRef::Base(a), _) => {
                    let mut validators = Vec::new();
                    for pos in 0..a.aggregation_bits.len() {
                        if a.aggregation_bits.get(pos).unwrap_or(false) {
                            let v = beacon
                                .validator_index(epoch, slot, data.index, pos)
                                .await
                                .with_context(|| format!("failed to get validator index for position {pos}"))
                                .context("failed to get attestating validator indexes")?;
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
                    for committee_index in 0..committee_bits.len() {
                        if !committee_bits.get(committee_index).unwrap_or(false) {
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

    async fn sync_committee_for_epoch(&self, epoch: u64) -> Result<Arc<SyncCommitteeByValidatorIndices>> {
        let beacon = &self.ctx.beacon;
        let meta = beacon.meta()?;
        let period = epoch / meta.epochs_per_sync_committee_period;
        if let Some(c) = self.sync_committees.lock().await.get(&period) {
            return Ok(Arc::clone(c));
        }
        let boundary = beacon
            .sync_committee_state_epoch(epoch)
            .context("failed to get sync committee period boundary")?;
        let committee = match beacon
            .client
            .get_beacon_states_sync_committees(
                StateId::Slot(Slot::new(boundary * meta.slots_per_epoch)),
                None,
            )
            .await
        {
            Ok(r) => r.data,
            Err(_) => {
                beacon
                    .client
                    .get_beacon_states_sync_committees(StateId::Finalized, Some(Epoch::new(epoch)))
                    .await
                    .map_err(err)
                    .context("failed to get sync committee from beacon node")?
                    .data
            }
        };
        let committee = Arc::new(committee);
        let mut cache = self.sync_committees.lock().await;
        if cache.len() >= 3 {
            cache.retain(|k, _| k.abs_diff(period) <= 1);
        }
        cache.insert(period, Arc::clone(&committee));
        Ok(committee)
    }

    async fn sync_aggregate(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let Ok(aggregate) = block.block.message().body().sync_aggregate() else {
            return Ok(Vec::new());
        };
        let meta = ctx.beacon.meta()?;
        let epoch = slot / meta.slots_per_epoch;
        let committee = self
            .sync_committee_for_epoch(epoch)
            .await
            .context("failed to get sync committee for slot")?;
        if committee.validator_aggregates.len() != 4 {
            bail!(
                "expected 4 validator aggregates, got {}",
                committee.validator_aggregates.len()
            );
        }
        let size = meta.sync_committee_size as usize;
        let per = size / 4;
        let bits = aggregate.sync_committee_bits.as_ssz_bytes();
        let mut participated = Vec::with_capacity(size);
        let mut missed = Vec::with_capacity(size);
        for i in 0..size {
            let validator = *committee.validator_aggregates[i / per]
                .indices
                .get(i % per)
                .ok_or_else(|| anyhow!("position {} out of range in aggregate {}", i % per, i / per))?;
            let byte = bits
                .get(i / 8)
                .ok_or_else(|| anyhow!("byte index {} out of range", i / 8))?;
            if byte & (1 << (i % 8)) != 0 {
                participated.push(validator);
            } else {
                missed.push(validator);
            }
        }
        let count = participated.len() as u64;
        Ok(vec![ctx.event(
            Name::BeaconApiEthV2BeaconBlockSyncAggregate,
            D::EthV2BeaconBlockSyncAggregate(x::SyncAggregateData {
                sync_committee_bits: hex0x(&bits),
                sync_committee_signature: ssz_hex(&aggregate.sync_committee_signature),
                validators_participated: participated.into_iter().filter_map(u64v).collect(),
                validators_missed: missed.into_iter().filter_map(u64v).collect(),
                participation_count: u64v(count),
            }),
            AD::EthV2BeaconBlockSyncAggregate(cm::AdditionalEthV2BeaconBlockSyncAggregateData {
                block: Some(ctx.block_identifier(block)),
                sync_committee_period: u64v(epoch / meta.epochs_per_sync_committee_period),
            }),
        )])
    }

    async fn block_reward(&self, block: &Block, slot: u64) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        let r = ctx
            .beacon
            .client
            .get_beacon_rewards_blocks(BlockId::Slot(Slot::new(slot)))
            .await
            .map_err(err)
            .with_context(|| format!("failed to get block rewards for slot {slot}"))?
            .data;
        Ok(vec![ctx.event(
            Name::BeaconApiEthV1BeaconBlockReward,
            D::EthV1BeaconBlockReward(x::BlockRewardData {
                proposer_index: u64v(r.proposer_index),
                total: u64v(r.total),
                attestations: u64v(r.attestations),
                sync_aggregate: u64v(r.sync_aggregate),
                proposer_slashings: u64v(r.proposer_slashings),
                attester_slashings: u64v(r.attester_slashings),
            }),
            AD::EthV1BeaconBlockReward(cm::AdditionalEthV1BeaconBlockRewardData {
                block: Some(ctx.block_identifier(block)),
            }),
        )])
    }

    async fn sync_committee_rewards(&self, block: &Block) -> Result<Vec<DecoratedEvent>> {
        let ctx = &*self.ctx;
        if !block.block.fork_name_unchecked().altair_enabled() {
            return Ok(Vec::new());
        }
        let id = ctx.block_identifier(block);
        let rewards = ctx
            .beacon
            .client
            .post_beacon_rewards_sync_committee(BlockId::Root(block.root), &[])
            .await
            .map_err(err)
            .context("failed to get sync committee rewards from beacon node")?
            .data;
        let mut summed: Vec<(u64, i64)> = Vec::with_capacity(rewards.len());
        let mut positions: HashMap<u64, usize> = HashMap::with_capacity(rewards.len());
        for r in rewards {
            if let Some(&i) = positions.get(&r.validator_index) {
                summed[i].1 += r.reward;
            } else {
                positions.insert(r.validator_index, summed.len());
                summed.push((r.validator_index, r.reward));
            }
        }
        Ok(summed
            .into_iter()
            .map(|(validator, reward)| {
                ctx.event(
                    Name::BeaconApiEthV1BeaconSyncCommitteeReward,
                    D::EthV1BeaconSyncCommitteeReward(x::SyncCommitteeRewardData {
                        validator_index: u64v(validator),
                        reward: i64v(reward),
                    }),
                    AD::EthV1BeaconSyncCommitteeReward(cm::AdditionalEthV1BeaconSyncCommitteeRewardData {
                        block: Some(id.clone()),
                    }),
                )
            })
            .collect())
    }

    async fn process_epoch_api(&self, epoch: u64) -> Result<Vec<DecoratedEvent>> {
        if self.kind.gloas_state() {
            return self.gloas_state_events(epoch).await;
        }
        let ctx = &*self.ctx;
        let beacon = &ctx.beacon;
        let spe = ctx.slots_per_epoch();
        let boundary = epoch * spe;
        let state_id = boundary.to_string();
        let state = StateId::Slot(Slot::new(boundary));
        Ok(match self.kind {
            Kind::ProposerDuty => {
                let duties = beacon
                    .client
                    .get_validator_duties_proposer(Epoch::new(epoch))
                    .await
                    .map_err(err)
                    .context("failed to fetch proposer duties")?
                    .data;
                duties
                    .into_iter()
                    .map(|d| {
                        let slot = d.slot.as_u64();
                        ctx.event(
                            Name::BeaconApiEthV1ProposerDuty,
                            D::EthV1ProposerDuty(v1::ProposerDuty {
                                slot: u64v(slot),
                                pubkey: ssz_hex(&d.pubkey),
                                validator_index: u64v(d.validator_index),
                            }),
                            AD::EthV1ProposerDuty(cm::AdditionalEthV1ProposerDutyData {
                                state_id: "finalized".into(),
                                slot: ctx.slot_v2(slot),
                                epoch: ctx.epoch_v2(slot / spe),
                            }),
                        )
                    })
                    .collect()
            }
            Kind::BeaconCommittee => {
                let committees = beacon
                    .client
                    .get_beacon_states_committees(state, None, None, None)
                    .await
                    .map_err(err)
                    .context("failed to fetch beacon committees")?
                    .ok_or_else(|| anyhow!("failed to fetch beacon committees: not found"))?
                    .data;
                let (min, max) = (boundary, boundary + spe - 1);
                let mut events = Vec::with_capacity(committees.len());
                for c in committees {
                    let slot = c.slot.as_u64();
                    if slot < min || slot > max {
                        bail!(
                            "beacon committee slot outside of epoch. (epoch: {epoch}, slot: {slot}, min: {min}, max: {max})"
                        );
                    }
                    events.push(ctx.event(
                        Name::BeaconApiEthV1BeaconCommittee,
                        D::EthV1BeaconCommittee(v1::Committee {
                            slot: u64v(slot),
                            index: u64v(c.index),
                            validators: c.validators.into_iter().filter_map(u64v).collect(),
                        }),
                        AD::EthV1BeaconCommittee(cm::AdditionalEthV1BeaconCommitteeData {
                            state_id: "finalized".into(),
                            slot: ctx.slot_v2(slot),
                            epoch: ctx.epoch_v2(slot / spe),
                        }),
                    ));
                }
                events
            }
            Kind::AttestationReward => {
                let rewards = beacon
                    .client
                    .post_beacon_rewards_attestations(Epoch::new(epoch), &Vec::<ValidatorId>::new())
                    .await
                    .map_err(err)
                    .context("failed to fetch attestation rewards")?
                    .data;
                let extra = cm::AdditionalEthV1BeaconAttestationRewardData {
                    state_id: "finalized".into(),
                    epoch: ctx.epoch_v2(epoch),
                };
                rewards
                    .total_rewards
                    .into_iter()
                    .map(|r| {
                        ctx.event(
                            Name::BeaconApiEthV1BeaconAttestationReward,
                            D::EthV1BeaconAttestationReward(x::AttestationRewardData {
                                validator_index: u64v(r.validator_index),
                                head: i64v(r.head),
                                target: i64v(r.target),
                                source: i64v(r.source),
                                inclusion_delay: r.inclusion_delay.and_then(|d| u64v(d.value)),
                                inactivity: i64v(r.inactivity),
                            }),
                            AD::EthV1BeaconAttestationReward(extra.clone()),
                        )
                    })
                    .collect()
            }
            Kind::Randao => {
                let randao = beacon
                    .client
                    .get_beacon_states_randao(state, None)
                    .await
                    .map_err(err)
                    .context("failed to fetch randao")?
                    .ok_or_else(|| anyhow!("no randao returned"))?
                    .data
                    .randao;
                vec![ctx.event(
                    Name::BeaconApiEthV1BeaconStateRandao,
                    D::EthV1BeaconStateRandao(x::RandaoData {
                        randao: root(&randao),
                    }),
                    AD::EthV1BeaconStateRandao(cm::AdditionalEthV1BeaconStateRandaoData {
                        epoch: ctx.epoch_v2(epoch),
                        state_id,
                    }),
                )]
            }
            Kind::FinalityCheckpoint => {
                let f = beacon
                    .client
                    .get_beacon_states_finality_checkpoints(state)
                    .await
                    .map_err(err)
                    .context("failed to fetch finality checkpoints")?
                    .ok_or_else(|| anyhow!("finality checkpoints response is nil"))?
                    .data;
                let cp = |c: &types::Checkpoint| {
                    Some(v1::Checkpoint {
                        epoch: c.epoch.as_u64(),
                        root: root(&c.root),
                    })
                };
                vec![ctx.event(
                    Name::BeaconApiEthV1BeaconStateFinalityCheckpoint,
                    D::EthV1BeaconStateFinalityCheckpoint(x::FinalityCheckpointData {
                        previous_justified: cp(&f.previous_justified),
                        current_justified: cp(&f.current_justified),
                        finalized: cp(&f.finalized),
                    }),
                    AD::EthV1BeaconStateFinalityCheckpoint(
                        cm::AdditionalEthV1BeaconStateFinalityCheckpointData {
                            epoch: ctx.epoch_v2(epoch),
                            state_id,
                        },
                    ),
                )]
            }
            Kind::PendingDeposit => {
                let deposits = beacon
                    .client
                    .get_beacon_states_pending_deposits(state)
                    .await
                    .map_err(err)
                    .context("failed to fetch pending deposits")?
                    .ok_or_else(|| anyhow!("pending deposits response is nil"))?
                    .into_data();
                deposits
                    .into_iter()
                    .enumerate()
                    .map(|(i, d)| {
                        ctx.event(
                            Name::BeaconApiEthV1BeaconStatePendingDeposit,
                            D::EthV1BeaconStatePendingDeposit(x::PendingDepositData {
                                pubkey: ssz_hex(&d.pubkey),
                                withdrawal_credentials: root(&d.withdrawal_credentials),
                                amount: u64v(d.amount),
                                signature: ssz_hex(&d.signature),
                                slot: u64v(d.slot.as_u64()),
                            }),
                            AD::EthV1BeaconStatePendingDeposit(
                                cm::AdditionalEthV1BeaconStatePendingDepositData {
                                    epoch: ctx.epoch_v2(epoch),
                                    state_id: state_id.clone(),
                                    position_in_queue: u64v(i as u64),
                                },
                            ),
                        )
                    })
                    .collect()
            }
            Kind::PendingPartialWithdrawal => {
                let items = beacon
                    .client
                    .get_beacon_states_pending_partial_withdrawals(state)
                    .await
                    .map_err(err)
                    .context("failed to fetch pending partial withdrawals")?
                    .ok_or_else(|| anyhow!("pending partial withdrawals response is nil"))?
                    .into_data();
                items
                    .into_iter()
                    .enumerate()
                    .map(|(i, w)| {
                        ctx.event(
                            Name::BeaconApiEthV1BeaconStatePendingPartialWithdrawal,
                            D::EthV1BeaconStatePendingPartialWithdrawal(x::PendingPartialWithdrawalData {
                                validator_index: u64v(w.validator_index),
                                amount: u64v(w.amount),
                                withdrawable_epoch: u64v(w.withdrawable_epoch.as_u64()),
                            }),
                            AD::EthV1BeaconStatePendingPartialWithdrawal(
                                cm::AdditionalEthV1BeaconStatePendingPartialWithdrawalData {
                                    epoch: ctx.epoch_v2(epoch),
                                    state_id: state_id.clone(),
                                    position_in_queue: u64v(i as u64),
                                },
                            ),
                        )
                    })
                    .collect()
            }
            Kind::PendingConsolidation => {
                let items = beacon
                    .client
                    .get_beacon_states_pending_consolidations(state)
                    .await
                    .map_err(err)
                    .context("failed to fetch pending consolidations")?
                    .ok_or_else(|| anyhow!("pending consolidations response is nil"))?
                    .into_data();
                items
                    .into_iter()
                    .enumerate()
                    .map(|(i, c)| {
                        ctx.event(
                            Name::BeaconApiEthV1BeaconStatePendingConsolidation,
                            D::EthV1BeaconStatePendingConsolidation(x::PendingConsolidationData {
                                source_index: u64v(c.source_index),
                                target_index: u64v(c.target_index),
                            }),
                            AD::EthV1BeaconStatePendingConsolidation(
                                cm::AdditionalEthV1BeaconStatePendingConsolidationData {
                                    epoch: ctx.epoch_v2(epoch),
                                    state_id: state_id.clone(),
                                    position_in_queue: u64v(i as u64),
                                },
                            ),
                        )
                    })
                    .collect()
            }
            _ => Vec::new(),
        })
    }

    async fn step_validators(&self, output: &Output, position: &Position) -> Result<()> {
        let ctx = &*self.ctx;
        let spe = ctx.slots_per_epoch();
        let epoch = position.next;
        let boundary = (epoch * spe).to_string();
        let validators = ctx
            .beacon
            .get_validators(&boundary)
            .await
            .context("failed to fetch validator states")?;
        let chunk = self.cfg.chunk_size.max(1);
        let events: Vec<DecoratedEvent> = validators
            .chunks(chunk)
            .map(|chunk| {
                let data = x::Validators {
                    validators: chunk
                        .iter()
                        .map(|v| v1::Validator {
                            index: u64v(v.index),
                            balance: u64v(v.balance),
                            status: crate::util::strv(v.status.to_string()),
                            data: Some(v1::ValidatorData {
                                pubkey: crate::util::strv(ssz_hex(&v.validator.pubkey)),
                                withdrawal_credentials: crate::util::strv(root(
                                    &v.validator.withdrawal_credentials,
                                )),
                                effective_balance: u64v(v.validator.effective_balance),
                                slashed: boolv(v.validator.slashed),
                                activation_epoch: u64v(v.validator.activation_epoch.as_u64()),
                                activation_eligibility_epoch: u64v(
                                    v.validator.activation_eligibility_epoch.as_u64(),
                                ),
                                exit_epoch: u64v(v.validator.exit_epoch.as_u64()),
                                withdrawable_epoch: u64v(v.validator.withdrawable_epoch.as_u64()),
                            }),
                        })
                        .collect(),
                };
                ctx.event(
                    Name::BeaconApiEthV1BeaconValidators,
                    D::EthV1Validators(data),
                    AD::EthV1Validators(cm::AdditionalEthV1ValidatorsData {
                        epoch: ctx.epoch_v2(epoch),
                    }),
                )
            })
            .collect();
        for e in &position.look_aheads {
            ctx.beacon.lazy_load_validators((e * spe).to_string()).await;
        }
        ctx.beacon.delete_validators(&boundary).await;
        output.send(events).await.context("failed to send events")?;
        self.iterator
            .update_location(position.next, position.direction)
            .await
    }

    async fn step_sync_committee(&self, output: &Output, position: &Position) -> Result<()> {
        let ctx = &*self.ctx;
        let meta = ctx.beacon.meta()?;
        let per = meta.epochs_per_sync_committee_period;
        let boundary = ctx
            .beacon
            .sync_committee_state_epoch(position.next)
            .context("failed to get sync committee period boundary")?;
        let process = position.next == boundary || position.direction == Direction::Backfill;
        if process {
            let period = boundary / per;
            let committee = ctx
                .beacon
                .client
                .get_beacon_states_sync_committees(
                    StateId::Slot(Slot::new(boundary * meta.slots_per_epoch)),
                    None,
                )
                .await
                .map_err(err)
                .context("failed to get sync committee from beacon node")
                .context("failed to fetch sync committee")?
                .data;
            let event = ctx.event(
                Name::BeaconApiEthV1BeaconSyncCommittee,
                D::EthV1BeaconSyncCommittee(x::SyncCommitteeData {
                    sync_committee: Some(v1::SyncCommittee {
                        validators: committee.validators.iter().copied().filter_map(u64v).collect(),
                        validator_aggregates: committee
                            .validator_aggregates
                            .iter()
                            .map(|a| v1::SyncCommitteeValidatorAggregate {
                                validators: a.indices.iter().copied().filter_map(u64v).collect(),
                            })
                            .collect(),
                    }),
                }),
                AD::EthV1BeaconSyncCommittee(cm::AdditionalEthV1BeaconSyncCommitteeData {
                    epoch: ctx.epoch_v2(boundary),
                    sync_committee_period: u64v(period),
                }),
            );
            output.send(vec![event]).await.context("failed to send events")?;
        }
        let update = if position.direction == Direction::Head {
            position.next
        } else {
            boundary
        };
        self.iterator.update_location(update, position.direction).await
    }
}

fn beacon_block(ctx: &Ctx, block: &Block, payload_present: Option<bool>) -> Result<DecoratedEvent> {
    let b = &block.block;
    let slot = b.slot().as_u64();
    let spe = ctx.slots_per_epoch();
    let data = event_block_v2(b)?;
    let message = message_ssz(b)?;
    let mut extra = cm::AdditionalEthV2BeaconBlockV2Data {
        slot: ctx.slot_v2(slot),
        epoch: ctx.epoch_v2(slot / spe),
        version: b.fork_name_unchecked().to_string(),
        block_root: root(&block.root),
        total_bytes: u64v(message.len() as u64),
        total_bytes_compressed: u64v(snappy_len(&message)?),
        finalized_when_requested: true,
        payload_present: payload_present.and_then(boolv),
        ..Default::default()
    };
    let fork = b.fork_name_unchecked();
    if fork.bellatrix_enabled() && !fork.gloas_enabled() {
        let txs = payload_parts(b)
            .ok_or_else(|| anyhow!("failed to get execution transactions"))?
            .transactions;
        let mut bytes = Vec::new();
        for t in txs {
            bytes.extend_from_slice(&t[..]);
        }
        extra.transactions_count = u64v(txs.len() as u64);
        extra.transactions_total_bytes = u64v(bytes.len() as u64);
        extra.transactions_total_bytes_compressed = u64v(snappy_len(&bytes)?);
    }
    Ok(ctx.event(
        Name::BeaconApiEthV2BeaconBlockV2,
        D::EthV2BeaconBlockV2(data),
        AD::EthV2BeaconBlockV2(extra),
    ))
}

fn snappy_len(data: &[u8]) -> Result<u64> {
    Ok(snap::raw::Encoder::new().compress_vec(data)?.len() as u64)
}

fn attester_slashings(b: &SignedBeaconBlock<E>) -> Vec<v1::AttesterSlashingV2> {
    #[expect(
        clippy::unnecessary_wraps,
        reason = "optional proto message fields take an Option"
    )]
    fn conv<S: Encode>(
        indices: &[u64],
        data: &types::AttestationData,
        sig: &S,
    ) -> Option<v1::IndexedAttestationV2> {
        Some(v1::IndexedAttestationV2 {
            attesting_indices: indices.iter().copied().filter_map(u64v).collect(),
            data: Some(v1::AttestationDataV2 {
                slot: u64v(data.slot.as_u64()),
                index: u64v(data.index),
                beacon_block_root: root(&data.beacon_block_root),
                source: Some(v1::CheckpointV2 {
                    epoch: u64v(data.source.epoch.as_u64()),
                    root: root(&data.source.root),
                }),
                target: Some(v1::CheckpointV2 {
                    epoch: u64v(data.target.epoch.as_u64()),
                    root: root(&data.target.root),
                }),
            }),
            signature: ssz_hex(sig),
        })
    }
    b.message()
        .body()
        .attester_slashings()
        .map(|s| match s {
            AttesterSlashingRef::Base(s) => v1::AttesterSlashingV2 {
                attestation_1: conv(
                    &s.attestation_1.attesting_indices,
                    &s.attestation_1.data,
                    &s.attestation_1.signature,
                ),
                attestation_2: conv(
                    &s.attestation_2.attesting_indices,
                    &s.attestation_2.data,
                    &s.attestation_2.signature,
                ),
            },
            AttesterSlashingRef::Electra(s) => v1::AttesterSlashingV2 {
                attestation_1: conv(
                    &s.attestation_1.attesting_indices,
                    &s.attestation_1.data,
                    &s.attestation_1.signature,
                ),
                attestation_2: conv(
                    &s.attestation_2.attesting_indices,
                    &s.attestation_2.data,
                    &s.attestation_2.signature,
                ),
            },
            AttesterSlashingRef::Gloas(s) => v1::AttesterSlashingV2 {
                attestation_1: conv(
                    &s.attestation_1.attesting_indices,
                    &s.attestation_1.data,
                    &s.attestation_1.signature,
                ),
                attestation_2: conv(
                    &s.attestation_2.attesting_indices,
                    &s.attestation_2.data,
                    &s.attestation_2.signature,
                ),
            },
        })
        .collect()
}

macro_rules! basic_list {
    ($b:expr, $field:ident) => {
        match $b {
            SignedBeaconBlock::Base(b) => &b.message.body.$field[..],
            SignedBeaconBlock::Altair(b) => &b.message.body.$field[..],
            SignedBeaconBlock::Bellatrix(b) => &b.message.body.$field[..],
            SignedBeaconBlock::Capella(b) => &b.message.body.$field[..],
            SignedBeaconBlock::Deneb(b) => &b.message.body.$field[..],
            SignedBeaconBlock::Electra(b) => &b.message.body.$field[..],
            SignedBeaconBlock::Fulu(b) => &b.message.body.$field[..],
            SignedBeaconBlock::Gloas(b) => &b.message.body.$field[..],
            other => bail!("unsupported block version {}", other.fork_name_unchecked()),
        }
    };
}

fn proposer_slashings(b: &SignedBeaconBlock<E>) -> Result<Vec<v1::ProposerSlashingV2>> {
    let header = |h: &types::SignedBeaconBlockHeader| {
        Some(v1::SignedBeaconBlockHeaderV2 {
            message: Some(v1::BeaconBlockHeaderV2 {
                slot: u64v(h.message.slot.as_u64()),
                proposer_index: u64v(h.message.proposer_index),
                parent_root: root(&h.message.parent_root),
                state_root: root(&h.message.state_root),
                body_root: root(&h.message.body_root),
            }),
            signature: ssz_hex(&h.signature),
        })
    };
    Ok(basic_list!(b, proposer_slashings)
        .iter()
        .map(|s| v1::ProposerSlashingV2 {
            signed_header_1: header(&s.signed_header_1),
            signed_header_2: header(&s.signed_header_2),
        })
        .collect())
}

fn voluntary_exits(b: &SignedBeaconBlock<E>) -> Result<Vec<v1::SignedVoluntaryExitV2>> {
    Ok(basic_list!(b, voluntary_exits)
        .iter()
        .map(|e| v1::SignedVoluntaryExitV2 {
            message: Some(v1::VoluntaryExitV2 {
                epoch: u64v(e.message.epoch.as_u64()),
                validator_index: u64v(e.message.validator_index),
            }),
            signature: ssz_hex(&e.signature),
        })
        .collect())
}

fn deposits(b: &SignedBeaconBlock<E>) -> Result<Vec<v1::DepositV2>> {
    Ok(basic_list!(b, deposits)
        .iter()
        .map(|d| v1::DepositV2 {
            proof: d.proof.iter().map(root).collect(),
            data: Some(v1::deposit_v2::Data {
                pubkey: ssz_hex(&d.data.pubkey),
                withdrawal_credentials: root(&d.data.withdrawal_credentials),
                amount: u64v(d.data.amount),
                signature: ssz_hex(&d.data.signature),
            }),
        })
        .collect())
}

fn bls_changes(b: &SignedBeaconBlock<E>) -> Result<Vec<v2::SignedBlsToExecutionChangeV2>> {
    let changes = match b {
        SignedBeaconBlock::Capella(b) => &b.message.body.bls_to_execution_changes[..],
        SignedBeaconBlock::Deneb(b) => &b.message.body.bls_to_execution_changes[..],
        SignedBeaconBlock::Electra(b) => &b.message.body.bls_to_execution_changes[..],
        SignedBeaconBlock::Fulu(b) => &b.message.body.bls_to_execution_changes[..],
        SignedBeaconBlock::Gloas(b) => &b.message.body.bls_to_execution_changes[..],
        other => bail!(
            "failed to obtain BLS to execution changes: unsupported block version {}",
            other.fork_name_unchecked()
        ),
    };
    Ok(changes
        .iter()
        .map(|c| v2::SignedBlsToExecutionChangeV2 {
            message: Some(v2::BlsToExecutionChangeV2 {
                validator_index: u64v(c.message.validator_index),
                from_bls_pubkey: ssz_hex(&c.message.from_bls_pubkey),
                to_execution_address: address(&c.message.to_execution_address),
            }),
            signature: ssz_hex(&c.signature),
        })
        .collect())
}

pub(crate) struct PayloadParts<'a> {
    pub(crate) transactions: &'a [types::Transaction<<E as types::EthSpec>::MaxBytesPerTransaction>],
    pub(crate) base_fee: alloy_primitives::U256,
    pub(crate) withdrawals: Option<&'a [types::Withdrawal]>,
}

pub(crate) fn payload_parts(b: &SignedBeaconBlock<E>) -> Option<PayloadParts<'_>> {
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

fn message_ssz(b: &SignedBeaconBlock<E>) -> Result<Vec<u8>> {
    Ok(match b {
        SignedBeaconBlock::Base(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Altair(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Bellatrix(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Capella(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Deneb(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Electra(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Fulu(b) => b.message.as_ssz_bytes(),
        SignedBeaconBlock::Gloas(b) => b.message.as_ssz_bytes(),
        other @ SignedBeaconBlock::Heze(_) => {
            bail!("unsupported block version: {}", other.fork_name_unchecked())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob(seed: u8) -> (Vec<u8>, types::KzgCommitment) {
        let mut blob = vec![0u8; kzg::BYTES_PER_BLOB];
        for (i, element) in blob.chunks_mut(32).enumerate() {
            element[31] = seed.wrapping_add(i as u8);
        }
        let bytes: &[u8; kzg::BYTES_PER_BLOB] = blob.as_slice().try_into().unwrap();
        let commitment = kzg_settings().unwrap().blob_to_kzg_commitment(bytes).unwrap();
        (blob, commitment)
    }

    fn matched(commitments: &[types::KzgCommitment], blobs: &[&Vec<u8>]) -> Result<Vec<Vec<u8>>> {
        let blobs = blobs.iter().map(|b| (*b).clone()).collect();
        let matched = blobs_by_commitment(commitments, blobs)?;
        for (m, c) in matched.iter().zip(commitments) {
            assert_eq!(m.commitment, *c);
        }
        Ok(matched.into_iter().map(|m| m.blob).collect())
    }

    #[test]
    fn blobs_match_commitments_when_a_block_commits_to_a_blob_twice() {
        let (a, commit_a) = blob(1);
        let (b, commit_b) = blob(2);
        let (c, commit_c) = blob(3);

        assert_eq!(
            matched(&[commit_a, commit_b], &[&a, &b]).unwrap(),
            vec![a.clone(), b.clone()]
        );
        assert_eq!(
            matched(&[commit_a, commit_b, commit_a, commit_c], &[&c, &a, &b]).unwrap(),
            vec![a.clone(), b.clone(), a.clone(), c]
        );
        assert_eq!(
            matched(&[commit_a, commit_b, commit_a], &[&a])
                .unwrap_err()
                .to_string(),
            "beacon node returned 1 blobs for 3 commitments, none for commitment 1"
        );
        assert!(matched(&[commit_a], &[]).is_err());
    }
}
