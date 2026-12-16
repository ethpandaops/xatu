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
mod table;
mod validators;
mod withdrawal;

use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow};
use eth2::types::SyncCommitteeByValidatorIndices;
use futures::{StreamExt, TryStreamExt};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use types::{ForkName, ListRef};
use xatu_ethereum::beacon_block::SignedBlock;
use xatu_proto::xatu::DecoratedEvent;

pub(crate) use table::{DERIVERS, Spec, spec};
use table::{Derive, Events, IteratorStart, LookAhead, SlotEvents};

use crate::{
    beacon::{E, SharedEnvelope},
    config::DeriverConfig,
    events::Ctx,
    iterator::{BackfillingCheckpoint, Position},
    output::Output,
    phase0::EpochRewards,
    steps,
};

fn fork_version(fork: &str) -> u64 {
    fork.parse::<ForkName>().map_or(0, |f| f as u64 + 1)
}

pub(crate) struct Deriver {
    pub(crate) spec: &'static Spec,
    pub(crate) cfg: DeriverConfig,
    pub(crate) iterator: BackfillingCheckpoint,
    pub(crate) ctx: Arc<Ctx>,
    sync_committees: Mutex<HashMap<u64, Arc<SyncCommitteeByValidatorIndices>>>,
    phase0_states: Mutex<HashMap<u64, Arc<EpochRewards>>>,
    bal_resume: Mutex<Option<(u64, u64)>>,
}
impl Deriver {
    pub(crate) fn new(
        spec: &'static Spec,
        cfg: DeriverConfig,
        iterator: BackfillingCheckpoint,
        ctx: Arc<Ctx>,
    ) -> Self {
        Self {
            spec,
            cfg,
            iterator,
            ctx,
            sync_committees: Mutex::new(HashMap::new()),
            phase0_states: Mutex::new(HashMap::new()),
            bal_resume: Mutex::new(None),
        }
    }

    fn type_name(&self) -> &'static str {
        self.spec.cannon_type.as_str_name()
    }

    pub(crate) async fn run(self: Arc<Self>, output: Arc<Output>, stop: CancellationToken) -> Result<()> {
        if stop.run_until_cancelled(self.wait_for_fork()).await.is_none() {
            return Ok(());
        }
        tracing::info!(deriver = self.type_name(), "Starting cannon event deriver");
        let module = self.spec.module;
        let name = self.type_name();
        if let Some(label) = self.spec.label {
            if let Some(deriver) = self.spec.start_log_name {
                tracing::info!(
                    module,
                    r#type = name,
                    enabled = self.cfg.enabled,
                    "Starting {deriver}"
                );
            }
            if let Derive::Validators = self.spec.derive {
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
            if let Derive::Phase0Reward = self.spec.derive {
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
        let fork = self.spec.fork;
        match self.spec.iterator_start {
            IteratorStart::AtFork => self.iterator.start(fork),
            IteratorStart::Early(epochs) => self.iterator.start_early(fork, epochs),
            IteratorStart::Until(end) => self.iterator.start_until(fork, end),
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
        let module = self.spec.module;
        let name = self.type_name();
        if self.spec.logs_failed_epoch {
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
        if self.spec.fork == "phase0" {
            return;
        }
        loop {
            let beacon = &self.ctx.beacon;
            let Ok(meta) = beacon.meta() else {
                tracing::error!(error = "spec is not available", "Failed to get spec");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            };
            let Some(fork_epoch) = meta.fork_epoch(self.spec.fork) else {
                tracing::error!(
                    error = format!("fork {} not found", self.spec.fork),
                    "unknown activation fork: {}",
                    self.spec.fork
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
                activation_fork_name = fork_version(self.spec.fork),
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
        match self.spec.derive {
            Derive::Epochs { events, look_ahead } => {
                self.step_epochs(output, position, events, look_ahead).await
            }
            Derive::SyncCommittee => self.step_sync_committee(output, &position).await,
            Derive::Validators => self.step_validators(output, &position).await,
            Derive::BlockAccessList(events) => self.step_block_access_list(output, &position, events).await,
            Derive::Phase0Reward => self.step_phase0(output, &position).await,
        }
    }

    async fn step_epochs(
        &self,
        output: &Output,
        position: Position,
        source: Events,
        look_ahead: LookAhead,
    ) -> Result<()> {
        if look_ahead == LookAhead::BlocksFirst {
            self.look_ahead(&position.look_aheads).await;
        }
        if self.cfg.workers > 1 && position.epochs.len() > 1 {
            futures::stream::iter(position.epochs.clone())
                .map(|epoch| async move {
                    let events = self
                        .process_epoch(epoch, source)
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
                let events = self.process_epoch(epoch, source).await.map_err(|e| {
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

    async fn process_epoch(&self, epoch: u64, source: Events) -> Result<Vec<DecoratedEvent>> {
        let slot_events = match source {
            Events::Slots(slot_events) => slot_events,
            Events::Api(epoch_events) => return epoch_events(&self.ctx, epoch).await,
            Events::GloasState(state_events) => return self.gloas_state_events(epoch, state_events).await,
        };
        let spe = self.ctx.slots_per_epoch();
        let mut all = Vec::new();
        for slot in epoch * spe..(epoch + 1) * spe {
            let events = self
                .process_slot(slot, slot_events)
                .await
                .with_context(|| format!("failed to process slot {slot}"))?;
            all.extend(events);
        }
        Ok(all)
    }

    async fn process_slot(&self, slot: u64, events: SlotEvents) -> Result<Vec<DecoratedEvent>> {
        let block = self
            .ctx
            .beacon
            .get_block(slot, false)
            .await
            .with_context(|| format!("failed to get beacon block for slot {slot}"))?;
        let Some(block) = block else {
            return Ok(Vec::new());
        };
        events(self, &block, slot).await
    }

    async fn envelope(&self, slot: u64) -> Result<SharedEnvelope> {
        self.ctx
            .beacon
            .execution_payload_envelope(&slot.to_string())
            .await
            .with_context(|| format!("failed to get execution payload envelope for slot {slot}"))
    }
}

struct PayloadParts<'a> {
    transactions: &'a [types::Transaction<<E as types::EthSpec>::MaxBytesPerTransaction>],
    base_fee: alloy_primitives::U256,
    excess_blob_gas: Option<u64>,
    withdrawals: Option<&'a [types::Withdrawal]>,
}

fn payload_parts(b: &SignedBlock<E>) -> Option<PayloadParts<'_>> {
    let payload = b
        .lighthouse()?
        .message()
        .body()
        .execution_payload()
        .ok()?
        .execution_payload_ref();
    Some(PayloadParts {
        transactions: payload.transactions_bounded().ok()?,
        base_fee: payload.base_fee_per_gas(),
        excess_blob_gas: payload.excess_blob_gas().ok(),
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
        BeaconBlock, ChainSpec, ExecutionBlockHash, ExecutionPayloadEnvelopeGloas, KzgCommitment,
        SignedBeaconBlock, SignedExecutionPayloadEnvelopeGloas, Slot,
    };
    use xatu_proto::xatu::{CannonType, ClientMeta, client_meta::AdditionalData, decorated_event::Data};

    use xatu_ethereum::heze;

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
    const PAYLOAD_BLOCK_NUMBER: u64 = 4242;

    fn block(spec: &ChainSpec, slot: u64, builds_on: u8, payload: u8) -> SignedBeaconBlock<E> {
        let mut block = BeaconBlock::<E>::empty(spec);
        let BeaconBlock::Gloas(gloas) = &mut block else {
            unreachable!("gloas genesis spec builds a gloas block");
        };
        gloas.slot = Slot::new(slot);
        let bid = &mut gloas.body.signed_execution_payload_bid.message;
        bid.blob_kzg_commitments = commitments().try_into().unwrap();
        bid.parent_block_hash = ExecutionBlockHash::repeat_byte(builds_on);
        bid.block_hash = ExecutionBlockHash::repeat_byte(payload);
        SignedBeaconBlock::with_empty_signature(block)
    }

    fn block_ssz(spec: &ChainSpec, slot: u64, builds_on: u8, payload: u8) -> Vec<u8> {
        block(spec, slot, builds_on, payload).as_ssz_bytes()
    }

    fn chain(spec: &ChainSpec, next_builds_on: Option<u8>) -> HashMap<u64, Vec<u8>> {
        let first = block(spec, SLOT, PARENT_PAYLOAD, PAYLOAD);
        let mut blocks = HashMap::from([(SLOT, first.as_ssz_bytes())]);
        if let Some(builds_on) = next_builds_on {
            let mut next = block(spec, SLOT + 1, builds_on, PAYLOAD + 1);
            if let SignedBeaconBlock::Gloas(b) = &mut next {
                b.message.parent_root = first.canonical_root();
            }
            blocks.insert(SLOT + 1, next.as_ssz_bytes());
        }
        blocks
    }

    fn envelope_ssz(spec: &ChainSpec, payload: u8) -> Vec<u8> {
        let mut message = ExecutionPayloadEnvelopeGloas::<E>::empty();
        message.beacon_block_root = block(spec, SLOT, PARENT_PAYLOAD, PAYLOAD).canonical_root();
        message.payload.block_hash = ExecutionBlockHash::repeat_byte(payload);
        message.payload.parent_hash = ExecutionBlockHash::repeat_byte(PARENT_PAYLOAD);
        message.payload.block_number = PAYLOAD_BLOCK_NUMBER;
        message.payload.transactions = vec![blob_transaction().try_into().unwrap()].try_into().unwrap();
        SignedExecutionPayloadEnvelopeGloas {
            message,
            signature: Signature::empty(),
        }
        .as_ssz_bytes()
    }

    fn gloas_spec() -> ChainSpec {
        ForkName::Gloas.make_genesis_spec(ChainSpec::mainnet())
    }

    type EnvelopeReply = Result<Vec<u8>, (StatusCode, &'static str)>;

    async fn gloas_node_without_blobs(
        blocks: HashMap<u64, Vec<u8>>,
        envelope: EnvelopeReply,
        network: &str,
    ) -> Arc<crate::beacon::BeaconNode> {
        node_without_blobs("gloas", blocks, envelope, None, network).await
    }

    async fn node_without_blobs(
        fork: &'static str,
        blocks: HashMap<u64, Vec<u8>>,
        envelope: EnvelopeReply,
        state: Option<Vec<u8>>,
        network: &str,
    ) -> Arc<crate::beacon::BeaconNode> {
        let block_fork = if fork == "heze" {
            types::ForkName::Heze
        } else {
            types::ForkName::Gloas
        };
        let headers: HashMap<String, (u64, types::Hash256)> = blocks
            .values()
            .map(|bytes| {
                let block = crate::beacon::Block::new(
                    xatu_ethereum::beacon_block::SignedBlock::from_ssz_bytes_by_fork(bytes, block_fork)
                        .unwrap(),
                );
                (
                    format!("{:?}", block.root),
                    (block.block.slot().as_u64(), block.block.parent_root()),
                )
            })
            .collect();
        let blocks = Arc::new(blocks);
        let genesis_time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - (SLOT + 10) * 12;
        let ssz = move |bytes: Vec<u8>| {
            (
                [
                    (header::CONTENT_TYPE, "application/octet-stream"),
                    (header::HeaderName::from_static("eth-consensus-version"), fork),
                ],
                bytes,
            )
                .into_response()
        };
        let mut spec = json!({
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
        });
        if fork == "heze" {
            spec["HEZE_FORK_EPOCH"] = json!("0");
        }
        let app = Router::new()
            .route(
                "/eth/v1/config/spec",
                get(move || async move { Json(json!({ "data": spec })) }),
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
                "/eth/v1/beacon/headers/{block_id}",
                get(move |Path(block_id): Path<String>| {
                    let header = headers.get(&block_id).copied();
                    async move {
                        let Some((slot, parent)) = header else {
                            return StatusCode::NOT_FOUND.into_response();
                        };
                        Json(json!({ "data": {
                            "root": block_id,
                            "canonical": true,
                            "header": {
                                "message": {
                                    "slot": slot.to_string(),
                                    "proposer_index": "0",
                                    "parent_root": format!("{parent:?}"),
                                    "state_root": format!("{:?}", types::Hash256::ZERO),
                                    "body_root": format!("{:?}", types::Hash256::ZERO),
                                },
                                "signature": format!("0x{}", "00".repeat(96)),
                            },
                        }}))
                        .into_response()
                    }
                }),
            )
            .route(
                "/eth/v1/beacon/execution_payload_envelopes/{block_id}",
                get(move || {
                    let envelope = envelope.clone();
                    async move {
                        match envelope {
                            Ok(bytes) => ssz(bytes),
                            Err((status, message)) => (
                                status,
                                Json(json!({ "code": status.as_u16(), "message": message })),
                            )
                                .into_response(),
                        }
                    }
                }),
            )
            .route(
                "/eth/v1/beacon/blobs/{block_id}",
                get(|| async { Json(json!({ "data": [], "finalized": true })) }),
            )
            .route(
                "/eth/v2/debug/beacon/states/{state_id}",
                get(move || {
                    let state = state.clone();
                    async move { state.map_or_else(|| StatusCode::NOT_FOUND.into_response(), ssz) }
                }),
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

    pub(in crate::derivers) async fn deriver(cannon_type: CannonType) -> Deriver {
        deriver_on(
            cannon_type,
            chain(&gloas_spec(), Some(PAYLOAD)),
            Ok(envelope_ssz(&gloas_spec(), PAYLOAD)),
            "mocknet",
        )
        .await
    }

    async fn deriver_on(
        cannon_type: CannonType,
        blocks: HashMap<u64, Vec<u8>>,
        envelope: EnvelopeReply,
        network: &str,
    ) -> Deriver {
        deriver_with(
            cannon_type,
            gloas_node_without_blobs(blocks, envelope, network).await,
        )
        .await
    }

    async fn deriver_with(cannon_type: CannonType, beacon: Arc<crate::beacon::BeaconNode>) -> Deriver {
        let store = Store::new(None);
        let iterator = BackfillingCheckpoint::new(
            cannon_type,
            coordinator(&store).await,
            Arc::clone(&beacon),
            0,
            IteratorConfig::default(),
        );
        let ctx = Ctx::new(beacon, ClientMeta::default(), Arc::new(AtomicI64::new(0)));
        Deriver::new(
            spec(cannon_type).unwrap(),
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

    fn slot_events(cannon_type: CannonType) -> SlotEvents {
        let Derive::Epochs {
            events: Events::Slots(events),
            ..
        } = spec(cannon_type).unwrap().derive
        else {
            unreachable!("{} derives per slot", cannon_type.as_str_name());
        };
        events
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
        let deriver = deriver(cannon_type).await;

        let events = deriver
            .process_slot(SLOT, slot_events(cannon_type))
            .await
            .unwrap();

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
        let deriver = deriver(cannon_type).await;

        let error = deriver
            .process_slot(SLOT, slot_events(cannon_type))
            .await
            .unwrap_err();

        assert_eq!(
            format!("{error:#}"),
            format!("beacon node returned 0 blobs for 2 commitments at slot {SLOT}")
        );
        assert_eq!(unavailable(cannon_type, "short"), 1.0);
    }

    #[derive(Debug, PartialEq)]
    struct GloasSlot {
        transactions: usize,
        payload_present: Option<bool>,
        block_transactions_count: Option<u64>,
        block_payload_number: Option<u64>,
        block_payload_hashes: Option<(String, String)>,
    }

    fn gloas_slot(events: &[DecoratedEvent]) -> GloasSlot {
        let transactions = events
            .iter()
            .filter(|e| matches!(e.data, Some(Data::EthV2BeaconBlockExecutionTransaction(_))))
            .count();
        let block = events
            .iter()
            .find_map(
                |e| match e.meta.as_ref()?.client.as_ref()?.additional_data.as_ref()? {
                    AdditionalData::EthV2BeaconBlockV2(extra) => Some(extra),
                    _ => None,
                },
            )
            .unwrap();
        GloasSlot {
            transactions,
            payload_present: block.payload_present.map(|v| v.value),
            block_transactions_count: block.transactions_count.map(|v| v.value),
            block_payload_number: block
                .execution_payload
                .as_ref()
                .and_then(|p| p.block_number.map(|v| v.value)),
            block_payload_hashes: block
                .execution_payload
                .as_ref()
                .map(|p| (p.block_hash.clone(), p.parent_hash.clone())),
        }
    }

    async fn derive_gloas_slot(next_builds_on: Option<u8>, envelope: EnvelopeReply) -> Result<GloasSlot> {
        let mut events = Vec::new();
        for cannon_type in [
            CannonType::BeaconApiEthV2BeaconBlockExecutionTransaction,
            CannonType::BeaconApiEthV2BeaconBlock,
        ] {
            let blocks = chain(&gloas_spec(), next_builds_on);
            let deriver = deriver_on(cannon_type, blocks, envelope.clone(), "orphannet").await;
            events.extend(deriver.process_slot(SLOT, slot_events(cannon_type)).await?);
        }
        Ok(gloas_slot(&events))
    }

    fn heze_fixture<T: ssz::Decode>(name: &str) -> T {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../ethereum/tests/fixtures/heze")
            .join(format!("{name}.ssz_snappy"));
        let ssz = snap::raw::Decoder::new()
            .decompress_vec(&std::fs::read(path).unwrap())
            .unwrap();
        T::from_ssz_bytes(&ssz).unwrap()
    }

    struct HezeChain {
        node: Arc<crate::beacon::BeaconNode>,
        root: types::Hash256,
        block: heze::SignedBeaconBlock<E>,
        envelope: heze::SignedExecutionPayloadEnvelope<E>,
        state: heze::BeaconState<E>,
    }

    async fn heze_chain(network: &str) -> HezeChain {
        let block_at = |slot: u64, builds_on: u8, payload: u8| {
            let mut block: heze::SignedBeaconBlock<E> = heze_fixture("signed_beacon_block");
            block.message.slot = Slot::new(slot);
            let bid = &mut block.message.body.signed_execution_payload_bid.message;
            bid.parent_block_hash = ExecutionBlockHash::repeat_byte(builds_on);
            bid.block_hash = ExecutionBlockHash::repeat_byte(payload);
            block
        };
        let block = block_at(SLOT, PARENT_PAYLOAD, PAYLOAD);
        let root = tree_hash::TreeHash::tree_hash_root(&block.message);
        let mut envelope: heze::SignedExecutionPayloadEnvelope<E> =
            heze_fixture("signed_execution_payload_envelope");
        envelope.message.beacon_block_root = root;
        envelope.message.payload.block_hash = ExecutionBlockHash::repeat_byte(PAYLOAD);
        let mut state: heze::BeaconState<E> = heze_fixture("beacon_state");
        state.slot = Slot::new(SLOT / 32 * 32);
        let mut next = block_at(SLOT + 1, PAYLOAD, PAYLOAD + 1);
        next.message.parent_root = root;
        let blocks = HashMap::from([(SLOT, block.as_ssz_bytes()), (SLOT + 1, next.as_ssz_bytes())]);
        let node = node_without_blobs(
            "heze",
            blocks,
            Ok(envelope.as_ssz_bytes()),
            Some(state.as_ssz_bytes()),
            network,
        )
        .await;
        HezeChain {
            node,
            root,
            block,
            envelope,
            state,
        }
    }

    fn additional(e: &DecoratedEvent) -> &AdditionalData {
        e.meta
            .as_ref()
            .and_then(|m| m.client.as_ref())
            .and_then(|c| c.additional_data.as_ref())
            .unwrap()
    }

    #[tokio::test]
    async fn heze_blocks_are_derived_without_eth1_data_and_at_their_spec_root() {
        let chain = heze_chain("hezenet").await;
        let cannon_type = CannonType::BeaconApiEthV2BeaconBlock;
        let deriver = deriver_with(cannon_type, Arc::clone(&chain.node)).await;

        let events = deriver
            .process_slot(SLOT, slot_events(cannon_type))
            .await
            .unwrap();

        let [event] = events.as_slice() else {
            panic!("one block event, got {}", events.len());
        };
        let Some(Data::EthV2BeaconBlockV2(block)) = &event.data else {
            panic!("block payload");
        };
        assert_eq!(
            block.version,
            xatu_proto::xatu::eth::v2::BlockVersion::Heze as i32
        );
        let Some(xatu_proto::xatu::eth::v2::event_block_v2::Message::GloasBlock(message)) = &block.message
        else {
            panic!("heze blocks use the gloas message");
        };
        let body = message.body.as_ref().unwrap();
        assert_eq!(body.eth1_data, None);
        assert_eq!(
            body.parent_execution_requests
                .as_ref()
                .unwrap()
                .validator_pq_registrations
                .len(),
            chain
                .block
                .message
                .body
                .parent_execution_requests
                .validator_pq_registrations
                .len()
        );
        let AdditionalData::EthV2BeaconBlockV2(extra) = additional(event) else {
            panic!("block additional data");
        };
        assert_eq!(extra.version, "heze");
        assert_eq!(extra.block_root, format!("{:#x}", chain.root));
        assert_eq!(extra.payload_present.as_ref().map(|v| v.value), Some(true));
        assert_eq!(
            extra.total_bytes.as_ref().map(|v| v.value),
            Some(chain.block.message.as_ssz_bytes().len() as u64)
        );
    }

    #[tokio::test]
    async fn heze_pq_registration_requests_are_derived_from_the_envelope() {
        let chain = heze_chain("hezenet").await;
        let requests = &chain.envelope.message.execution_requests;

        let cannon_type = CannonType::BeaconApiEthV2BeaconBlockExecutionRequestValidatorPqRegistration;
        let deriver = deriver_with(cannon_type, Arc::clone(&chain.node)).await;
        let events = deriver
            .process_slot(SLOT, slot_events(cannon_type))
            .await
            .unwrap();
        assert_eq!(events.len(), requests.validator_pq_registrations.len());
        for (i, (event, want)) in events
            .iter()
            .zip(requests.validator_pq_registrations.iter())
            .enumerate()
        {
            let Some(Data::EthV2BeaconBlockExecutionRequestValidatorPqRegistration(r)) = &event.data else {
                panic!("validator PQ registration payload");
            };
            assert_eq!(
                r.pq_data.as_ref().unwrap().value,
                alloy_primitives::hex::encode_prefixed(&want.pq_data[..])
            );
            assert_eq!(
                r.validator_pubkey.as_ref().unwrap().value,
                alloy_primitives::hex::encode_prefixed(want.validator_pubkey.as_serialized())
            );
            let AdditionalData::EthV2BeaconBlockExecutionRequestValidatorPqRegistration(extra) =
                additional(event)
            else {
                panic!("validator PQ registration additional data");
            };
            assert_eq!(extra.position_in_block.as_ref().map(|v| v.value), Some(i as u64));
            assert_eq!(
                extra.block_number.as_ref().map(|v| v.value),
                Some(chain.envelope.message.payload.block_number)
            );
            let block = extra.block.as_ref().unwrap();
            assert_eq!(
                (block.version.as_str(), block.root.clone()),
                ("heze", format!("{:#x}", chain.root))
            );
        }

        let cannon_type = CannonType::BeaconApiEthV2BeaconBlockExecutionRequestBuilderPqRegistration;
        let deriver = deriver_with(cannon_type, Arc::clone(&chain.node)).await;
        let events = deriver
            .process_slot(SLOT, slot_events(cannon_type))
            .await
            .unwrap();
        let got: Vec<_> = events
            .iter()
            .map(|e| match &e.data {
                Some(Data::EthV2BeaconBlockExecutionRequestBuilderPqRegistration(r)) => {
                    r.pq_data.as_ref().unwrap().value.clone()
                }
                _ => panic!("builder PQ registration payload"),
            })
            .collect();
        let want: Vec<_> = requests
            .builder_pq_registrations
            .iter()
            .map(|r| alloy_primitives::hex::encode_prefixed(&r.pq_data[..]))
            .collect();
        assert_eq!(got, want);
    }

    #[tokio::test]
    async fn gloas_state_derivers_read_heze_states() {
        let chain = heze_chain("hezenet").await;
        let cannon_type = CannonType::BeaconApiEthV1BeaconStateBuilder;
        let deriver = deriver_with(cannon_type, Arc::clone(&chain.node)).await;
        let Derive::Epochs { events, .. } = spec(cannon_type).unwrap().derive else {
            unreachable!("builders derive per epoch");
        };

        let events = deriver.process_epoch(SLOT / 32, events).await.unwrap();

        let pubkeys: Vec<_> = events
            .iter()
            .map(|e| match &e.data {
                Some(Data::EthV1BeaconStateBuilder(b)) => b.pubkey.clone(),
                _ => panic!("builder payload"),
            })
            .collect();
        let want: Vec<_> = chain
            .state
            .builders
            .iter()
            .map(|b| alloy_primitives::hex::encode_prefixed(b.pubkey.as_serialized()))
            .collect();
        assert_ne!(want.len(), 0);
        assert_eq!(pubkeys, want);
    }

    #[tokio::test(start_paused = true)]
    async fn a_gloas_payload_is_canonical_only_when_the_next_bid_builds_on_it() {
        let applied = GloasSlot {
            transactions: 1,
            payload_present: Some(true),
            block_transactions_count: Some(1),
            block_payload_number: Some(PAYLOAD_BLOCK_NUMBER),
            block_payload_hashes: Some((
                format!("0x{}", alloy_primitives::hex::encode([PAYLOAD; 32])),
                format!("0x{}", alloy_primitives::hex::encode([PARENT_PAYLOAD; 32])),
            )),
        };
        let not_applied = GloasSlot {
            transactions: 0,
            payload_present: Some(false),
            block_transactions_count: None,
            block_payload_number: None,
            block_payload_hashes: None,
        };
        assert_eq!(
            derive_gloas_slot(Some(PAYLOAD), Ok(envelope_ssz(&gloas_spec(), PAYLOAD)))
                .await
                .unwrap(),
            applied
        );
        assert_eq!(
            derive_gloas_slot(Some(PARENT_PAYLOAD), Ok(envelope_ssz(&gloas_spec(), PAYLOAD)))
                .await
                .unwrap(),
            not_applied
        );
        let prysm_orphan = Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not reconstruct execution payload envelope: execution payload not found",
        ));
        assert_eq!(
            derive_gloas_slot(Some(PARENT_PAYLOAD), prysm_orphan)
                .await
                .unwrap(),
            not_applied
        );
        let withheld = Err((StatusCode::NOT_FOUND, "envelope not found"));
        assert_eq!(
            derive_gloas_slot(Some(PARENT_PAYLOAD), withheld.clone())
                .await
                .unwrap(),
            not_applied
        );
        let unserved = derive_gloas_slot(Some(PAYLOAD), withheld).await.unwrap_err();
        assert!(format!("{unserved:#}").contains("404"), "{unserved:#}");
        let undecided = derive_gloas_slot(None, Ok(envelope_ssz(&gloas_spec(), PAYLOAD)))
            .await
            .unwrap_err();
        assert!(
            format!("{undecided:#}").contains("whether the chain applied it is undetermined"),
            "{undecided:#}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn an_envelope_for_another_payload_than_the_bid_fails_the_slot() {
        let other = Ok(envelope_ssz(&gloas_spec(), 9));
        let error = derive_gloas_slot(Some(PAYLOAD), other).await.unwrap_err();
        assert!(
            format!("{error:#}").contains("does not match bid block hash"),
            "{error:#}"
        );
    }
}
