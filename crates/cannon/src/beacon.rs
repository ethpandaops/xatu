use std::{
    collections::HashMap,
    str::FromStr,
    sync::{Arc, OnceLock, RwLock},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    BeaconNodeHttpClient, Timeouts,
    mixin::{RequestAccept, ResponseOptional},
    types::{
        Accept, BlockId, CommitteeData, FinalityCheckpointsData, GenericResponse, GenesisData, StateId,
        SyncingData, ValidatorData,
    },
};
use futures::TryStreamExt;
use moka::{future::Cache, policy::EvictionPolicy};
use prometheus::{CounterVec, GaugeVec, HistogramVec};
use sensitive_url::SensitiveUrl;
use serde::Deserialize as _;
use serde_json::Value;
use slot_clock::{SlotClock, SystemTimeSlotClock};
use ssz::Decode;
use tokio::sync::{Mutex, Semaphore, mpsc};
use tokio_util::{
    io::{StreamReader, SyncIoBridge},
    sync::CancellationToken,
    task::TaskTracker,
};
use types::{
    BeaconState, BlobSchedule, ChainSpec, Epoch, EthSpec, Hash256, MainnetEthSpec, SignedBeaconBlock,
    SignedBlindedBeaconBlock, SignedExecutionPayloadEnvelope, Slot, Transactions,
};
use xatu_common::metrics;

use crate::{
    blockarchive::{self, Archive},
    config::{BeaconConfig, BlockArchiveConfig},
    gloas::GloasEpochState,
    util,
};

pub(crate) type E = MainnetEthSpec;

pub(crate) struct Block {
    pub(crate) block: SignedBeaconBlock<E>,
    pub(crate) root: Hash256,
}

pub(crate) type SharedBlock = Option<Arc<Block>>;

pub(crate) type SharedEnvelope = Option<Arc<SignedExecutionPayloadEnvelope<E>>>;

const MAX_BEACON_STATE_SSZ_SIZE: usize = 1 << 30;

pub(crate) struct Metadata {
    pub(crate) spec: Arc<ChainSpec>,
    pub(crate) raw: HashMap<String, Value>,
    pub(crate) genesis_time: u64,
    pub(crate) slot_duration: Duration,
    pub(crate) slots_per_epoch: u64,
    pub(crate) epochs_per_sync_committee_period: u64,
    pub(crate) sync_committee_size: u64,
    pub(crate) deposit_chain_id: u64,
}

impl Metadata {
    pub(crate) fn spec_u64(&self, key: &str) -> Option<u64> {
        spec_u64(&self.raw, key)
    }

    pub(crate) fn fork_epoch(&self, fork: &str) -> Option<u64> {
        if fork == "phase0" {
            return Some(0);
        }
        self.spec_u64(&format!("{}_FORK_EPOCH", fork.to_uppercase()))
    }

    pub(crate) fn max_blobs_per_block(&self, epoch: Epoch) -> Option<u64> {
        let active = |fork: Option<Epoch>| fork.is_some_and(|f| epoch >= f);
        let scheduled = self
            .raw
            .get("BLOB_SCHEDULE")
            .and_then(|s| BlobSchedule::deserialize(s).ok())
            .and_then(|s| s.max_blobs_for_epoch(epoch));
        match scheduled {
            Some(max) if active(self.spec.fulu_fork_epoch) => Some(max),
            _ if active(self.spec.electra_fork_epoch) => self.spec_u64("MAX_BLOBS_PER_BLOCK_ELECTRA"),
            _ if active(self.spec.deneb_fork_epoch) => self.spec_u64("MAX_BLOBS_PER_BLOCK"),
            _ => None,
        }
    }
}

fn spec_u64(raw: &HashMap<String, Value>, key: &str) -> Option<u64> {
    match raw.get(key)? {
        Value::String(s) => s.parse().ok(),
        Value::Number(n) => n.as_u64(),
        _ => None,
    }
}

fn set_fork_epochs(spec: &mut ChainSpec, raw: &HashMap<String, Value>) {
    let fork = |name: &str| spec_u64(raw, &format!("{name}_FORK_EPOCH")).map(Epoch::new);
    spec.altair_fork_epoch = fork("ALTAIR");
    spec.bellatrix_fork_epoch = fork("BELLATRIX");
    spec.capella_fork_epoch = fork("CAPELLA");
    spec.deneb_fork_epoch = fork("DENEB");
    spec.electra_fork_epoch = fork("ELECTRA");
    spec.fulu_fork_epoch = fork("FULU");
    spec.gloas_fork_epoch = fork("GLOAS");
    spec.heze_fork_epoch = fork("HEZE");
}

const BEACON_MODULE: &str = "cannon/ethereum/beacon";
const METADATA_MODULE: &str = "cannon/ethereum/metadata";

pub(crate) struct Network {
    pub(crate) name: String,
    pub(crate) id: u64,
}

struct Metrics {
    fetched: CounterVec,
    errors: CounterVec,
    hit: CounterVec,
    miss: CounterVec,
    queue: GaugeVec,
    state_hit: CounterVec,
    state_fetch: HistogramVec,
}

impl Metrics {
    fn new() -> Self {
        let labels = &["network", "beacon"];
        Self {
            fetched: metrics::counter_vec(
                "xatu_cannon_ethereum_blocks_fetched_total",
                "The number of blocks that have been fetched",
                labels,
            ),
            errors: metrics::counter_vec(
                "xatu_cannon_ethereum_blocks_fetch_errors_total",
                "The number of blocks that have failed to be fetched",
                labels,
            ),
            hit: metrics::counter_vec(
                "xatu_cannon_ethereum_block_cache_hit_total",
                "The number of times a block was found in the cache",
                labels,
            ),
            miss: metrics::counter_vec(
                "xatu_cannon_ethereum_block_cache_miss_total",
                "The number of times a block was not found in the cache",
                labels,
            ),
            queue: metrics::gauge_vec(
                "xatu_cannon_ethereum_preload_block_queue_size",
                "The number of blocks in the preload queue",
                labels,
            ),
            state_hit: metrics::counter_vec(
                "xatu_cannon_ethereum_beacon_state_cache_hit_total",
                "The number of times a beacon state was served from the cache",
                labels,
            ),
            state_fetch: metrics::histogram_vec(
                "xatu_cannon_ethereum_beacon_state_fetch_duration_seconds",
                "The time taken to download and decode a beacon state",
                vec![1.0, 2.0, 5.0, 10.0, 20.0, 30.0, 60.0, 120.0, 300.0],
                labels,
            ),
        }
    }
}

pub(crate) struct BeaconNode {
    pub(crate) client: BeaconNodeHttpClient,
    name: String,
    cfg: BeaconConfig,
    override_network_name: String,
    meta: RwLock<Option<Arc<Metadata>>>,
    network: OnceLock<Network>,
    clock: OnceLock<SystemTimeSlotClock>,
    node_version: RwLock<String>,
    finality: RwLock<Option<FinalityCheckpointsData>>,
    syncing: RwLock<Option<SyncingData>>,
    blocks: Cache<u64, SharedBlock>,
    fetch_sem: Semaphore,
    preload_tx: mpsc::Sender<u64>,
    preload_rx: Mutex<Option<mpsc::Receiver<u64>>>,
    committees: Cache<u64, Arc<Vec<CommitteeData>>>,
    committee_lock: Mutex<()>,
    validators: Cache<String, Arc<Vec<ValidatorData>>>,
    validators_sem: Semaphore,
    validators_tx: mpsc::Sender<String>,
    validators_rx: Mutex<Option<mpsc::Receiver<String>>>,
    envelopes: Cache<String, SharedEnvelope>,
    gloas_states: Cache<String, Arc<GloasEpochState>>,
    state_sem: Semaphore,
    metrics: Metrics,
    archive: Option<Arc<Archive>>,
    archive_network: String,
    tasks: TaskTracker,
    stopping: CancellationToken,
}

impl BeaconNode {
    pub(crate) fn new(
        name: &str,
        cfg: &BeaconConfig,
        archive: &BlockArchiveConfig,
        override_network_name: &str,
    ) -> Result<Arc<Self>> {
        let url =
            SensitiveUrl::parse(&cfg.address).map_err(|e| anyhow!("invalid beacon node address: {e:?}"))?;
        let mut headers = reqwest::header::HeaderMap::new();
        for (k, v) in &cfg.headers {
            headers.insert(
                reqwest::header::HeaderName::from_str(k)?,
                reqwest::header::HeaderValue::from_str(v)?,
            );
        }
        let http = reqwest::Client::builder().default_headers(headers).build()?;
        let client =
            BeaconNodeHttpClient::from_components(url, http, Timeouts::set_all(Duration::from_secs(360)));
        let (preload_tx, preload_rx) = mpsc::channel(cfg.block_preload_queue_size.max(1) as usize);
        let (validators_tx, validators_rx) = mpsc::channel(2);
        let (mut block_cache_size, mut envelope_cache_size) = (cfg.block_cache_size, 256);
        if archive.enabled {
            block_cache_size = block_cache_size.max(blockarchive::max_fetch_slots(archive));
            envelope_cache_size = block_cache_size.max(envelope_cache_size);
        }
        let mut blocks = Cache::builder()
            .max_capacity(block_cache_size)
            .eviction_policy(EvictionPolicy::lru());
        if !cfg.block_cache_ttl.is_zero() {
            blocks = blocks.time_to_live(cfg.block_cache_ttl.min(Duration::from_hours(100 * 365 * 24)));
        }
        let blocks = blocks.build();
        if !override_network_name.is_empty() {
            tracing::info!(
                module = METADATA_MODULE,
                name = override_network_name,
                "Overriding network name"
            );
        }
        let archive_network = archive.network.clone();
        let archive = archive
            .enabled
            .then(|| Archive::new(archive, canonical_block(client.clone())))
            .transpose()?;
        Ok(Arc::new(Self {
            client,
            name: name.to_string(),
            cfg: cfg.clone(),
            override_network_name: override_network_name.to_string(),
            meta: RwLock::new(None),
            network: OnceLock::new(),
            clock: OnceLock::new(),
            node_version: RwLock::new(String::new()),
            finality: RwLock::new(None),
            syncing: RwLock::new(None),
            blocks,
            fetch_sem: Semaphore::new(cfg.block_preload_workers.max(1) as usize),
            preload_tx,
            preload_rx: Mutex::new(Some(preload_rx)),
            committees: Cache::builder()
                .max_capacity(256)
                .time_to_live(Duration::from_mins(90))
                .eviction_policy(EvictionPolicy::lru())
                .build(),
            committee_lock: Mutex::new(()),
            validators: Cache::builder()
                .max_capacity(4)
                .time_to_live(Duration::from_secs(300))
                .eviction_policy(EvictionPolicy::lru())
                .build(),
            validators_sem: Semaphore::new(1),
            validators_tx,
            validators_rx: Mutex::new(Some(validators_rx)),
            envelopes: Cache::builder()
                .max_capacity(envelope_cache_size)
                .time_to_live(Duration::from_hours(1))
                .build(),
            gloas_states: Cache::builder()
                .max_capacity(8)
                .time_to_live(Duration::from_mins(5))
                .build(),
            state_sem: Semaphore::new(1),
            metrics: Metrics::new(),
            archive,
            archive_network,
            tasks: TaskTracker::new(),
            stopping: CancellationToken::new(),
        }))
    }

    pub(crate) fn meta(&self) -> Result<Arc<Metadata>> {
        self.meta
            .read()
            .map_err(|_| anyhow!("metadata lock poisoned"))?
            .clone()
            .ok_or_else(|| anyhow!("spec is not available"))
    }

    pub(crate) fn network(&self) -> &Network {
        static NONE: Network = Network {
            name: String::new(),
            id: 0,
        };
        self.network.get().unwrap_or(&NONE)
    }

    pub(crate) fn network_name(&self) -> &str {
        &self.network().name
    }

    pub(crate) fn node_version(&self) -> String {
        self.node_version
            .read()
            .map_or_else(|_| String::new(), |v| v.clone())
    }

    pub(crate) fn clock(&self) -> Result<&SystemTimeSlotClock> {
        self.clock.get().ok_or_else(|| anyhow!("missing wallclock"))
    }

    pub(crate) fn current_slot(&self) -> u64 {
        self.clock()
            .ok()
            .and_then(SlotClock::now)
            .map_or(0, |s| s.as_u64())
    }

    pub(crate) fn current_epoch(&self) -> u64 {
        let spe = self.meta().map_or(32, |m| m.slots_per_epoch);
        self.current_slot() / spe
    }

    pub(crate) fn slot_start(&self, slot: u64) -> Duration {
        self.meta().map_or(Duration::ZERO, |m| {
            let slot_ms = u64::try_from(m.slot_duration.as_millis()).unwrap_or(u64::MAX);
            Duration::from_millis(
                m.genesis_time
                    .saturating_mul(1000)
                    .saturating_add(slot.saturating_mul(slot_ms)),
            )
        })
    }

    pub(crate) fn epoch_start(&self, epoch: u64) -> Duration {
        let spe = self.meta().map_or(32, |m| m.slots_per_epoch);
        self.slot_start(epoch.saturating_mul(spe))
    }

    pub(crate) fn duration_to_next_epoch(&self) -> Duration {
        let spe = self.meta().map_or(32, |m| m.slots_per_epoch);
        self.clock()
            .ok()
            .and_then(|c| c.duration_to_next_epoch(spe))
            .unwrap_or(Duration::from_secs(12))
    }

    pub(crate) fn finality(&self) -> Result<FinalityCheckpointsData> {
        self.finality
            .read()
            .map_err(|_| anyhow!("finality lock poisoned"))?
            .clone()
            .ok_or_else(|| anyhow!("finality not available"))
    }

    async fn refresh_metadata(&self) -> Result<()> {
        let raw: HashMap<String, Value> = self.client.get_config_spec().await.map_err(err)?.data;
        let genesis: GenesisData = self.client.get_beacon_genesis().await.map_err(err)?.data;
        let version = self.client.get_node_version().await.map_err(err)?.data.version;
        let slot_duration = spec_u64(&raw, "SECONDS_PER_SLOT")
            .map(Duration::from_secs)
            .or_else(|| spec_u64(&raw, "SLOT_DURATION_MS").map(Duration::from_millis))
            .context("spec has no SECONDS_PER_SLOT")?;
        let slots_per_epoch = spec_u64(&raw, "SLOTS_PER_EPOCH").context("spec has no SLOTS_PER_EPOCH")?;
        if slots_per_epoch != 32 {
            bail!("only mainnet-preset networks (SLOTS_PER_EPOCH=32) are supported, got {slots_per_epoch}");
        }
        let slot_ms = u64::try_from(slot_duration.as_millis()).unwrap_or(u64::MAX);
        let mut spec = ChainSpec::mainnet().set_slot_duration_ms::<E>(slot_ms);
        set_fork_epochs(&mut spec, &raw);
        if let Some(id) = spec_u64(&raw, "DEPOSIT_CHAIN_ID") {
            spec.deposit_chain_id = id;
        }
        let meta = Metadata {
            spec: Arc::new(spec),
            genesis_time: genesis.genesis_time,
            slot_duration,
            slots_per_epoch,
            epochs_per_sync_committee_period: spec_u64(&raw, "EPOCHS_PER_SYNC_COMMITTEE_PERIOD")
                .unwrap_or(256),
            sync_committee_size: spec_u64(&raw, "SYNC_COMMITTEE_SIZE").unwrap_or(512),
            deposit_chain_id: spec_u64(&raw, "DEPOSIT_CHAIN_ID").unwrap_or(0),
            raw,
        };
        if version.is_empty() {
            bail!("node version is not available");
        }
        *self.node_version.write().map_err(|_| anyhow!("lock poisoned"))? = version;
        if self.clock.get().is_none() {
            let _ = self.clock.set(SystemTimeSlotClock::new(
                Slot::new(0),
                Duration::from_secs(genesis.genesis_time),
                slot_duration,
            ));
        }
        if self.network.get().is_none() {
            let root = util::hex0x(genesis.genesis_validators_root.as_slice());
            let name = if self.override_network_name.is_empty() {
                xatu_common::networks::from_genesis_root(&root)
                    .map_or("unknown", |(_, name)| name)
                    .to_string()
            } else {
                self.override_network_name.clone()
            };
            tracing::info!(
                module = METADATA_MODULE,
                name = %name,
                id = meta.deposit_chain_id,
                "Detected ethereum network"
            );
            let _ = self.network.set(Network {
                name,
                id: meta.deposit_chain_id,
            });
        }
        *self.meta.write().map_err(|_| anyhow!("lock poisoned"))? = Some(Arc::new(meta));
        Ok(())
    }

    async fn refresh_spec(&self) -> Result<()> {
        let raw: HashMap<String, Value> = self.client.get_config_spec().await.map_err(err)?.data;
        let current = self.meta()?;
        let mut spec = (*current.spec).clone();
        set_fork_epochs(&mut spec, &raw);
        let meta = Metadata {
            spec: Arc::new(spec),
            raw,
            genesis_time: current.genesis_time,
            slot_duration: current.slot_duration,
            slots_per_epoch: current.slots_per_epoch,
            epochs_per_sync_committee_period: current.epochs_per_sync_committee_period,
            sync_committee_size: current.sync_committee_size,
            deposit_chain_id: current.deposit_chain_id,
        };
        *self.meta.write().map_err(|_| anyhow!("lock poisoned"))? = Some(Arc::new(meta));
        Ok(())
    }

    async fn refresh_syncing(&self) -> Result<()> {
        let data = self.client.get_node_syncing().await.map_err(err)?.data;
        *self.syncing.write().map_err(|_| anyhow!("lock poisoned"))? = Some(data);
        Ok(())
    }

    async fn refresh_finality(&self) -> Result<()> {
        let data = self
            .client
            .get_beacon_states_finality_checkpoints(StateId::Head)
            .await
            .map_err(err)?
            .ok_or_else(|| anyhow!("finality not found"))?
            .data;
        *self.finality.write().map_err(|_| anyhow!("lock poisoned"))? = Some(data);
        Ok(())
    }

    fn spawn<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let stopping = self.stopping.clone();
        self.tasks.spawn(async move {
            tokio::select! {
                () = stopping.cancelled() => {}
                () = fut => {}
            }
        });
    }

    /// Stops the refresh loops and preload workers [`Self::start`] runs in the background, and waits
    /// for them.
    pub(crate) async fn stop(&self) {
        self.stopping.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }

    pub(crate) async fn start(self: &Arc<Self>) -> Result<()> {
        tracing::info!(module = "consensus/beacon", "Starting beacon...");
        tracing::info!(module = BEACON_MODULE, service = "metadata", "Starting service");
        tracing::info!(module = "consensus/beacon", "Beacon started!");
        let mut delay = Duration::from_millis(500);
        loop {
            match self.refresh_metadata().await {
                Ok(()) => break,
                Err(e) => {
                    tracing::warn!(
                        module = METADATA_MODULE,
                        error = %e,
                        next_attempt = u64::try_from(delay.as_nanos()).unwrap_or(u64::MAX),
                        "Failed to refresh metadata"
                    );
                    tokio::time::sleep(delay).await;
                    delay = (delay * 2).min(Duration::from_secs(60));
                }
            }
        }
        tracing::info!(module = BEACON_MODULE, service = "metadata", "Service is ready");
        tracing::info!(module = BEACON_MODULE, service = "duties", "Starting service");
        tracing::info!(module = BEACON_MODULE, service = "duties", "Service is ready");
        if self.network().name == "unknown" {
            bail!(
                "unknown network detected. Please override the network name via config if you are using a custom network"
            );
        }
        tracing::info!(module = BEACON_MODULE, "All services are ready");
        if let Err(e) = self.refresh_syncing().await {
            tracing::warn!(error = %e, "Failed to fetch sync status");
        }
        if let Err(e) = self.refresh_finality().await {
            tracing::error!(error = %e, "Failed to fetch initial head finality");
        }

        let node = Arc::clone(self);
        self.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3));
            loop {
                tick.tick().await;
                if let Err(e) = node.refresh_syncing().await {
                    tracing::debug!(error = %e, "Failed to fetch sync status");
                }
            }
        });

        let node = Arc::clone(self);
        self.spawn(async move {
            loop {
                tokio::time::sleep(node.duration_to_next_epoch() + Duration::from_secs(3)).await;
                if let Err(e) = node.refresh_finality().await {
                    tracing::debug!(error = %e, "Failed to fetch finality");
                }
                if let Err(e) = node.refresh_spec().await {
                    tracing::error!(error = %e, "Failed to refresh spec");
                }
            }
        });

        let node = Arc::clone(self);
        self.spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_mins(15));
            tick.tick().await;
            loop {
                tick.tick().await;
                if let Ok(v) = node.client.get_node_version().await
                    && let Ok(mut w) = node.node_version.write()
                {
                    *w = v.data.version;
                }
            }
        });

        if let Some(rx) = self.preload_rx.lock().await.take() {
            let rx = Arc::new(Mutex::new(rx));
            for _ in 0..self.cfg.block_preload_workers.max(1) {
                let node = Arc::clone(self);
                let rx = Arc::clone(&rx);
                self.spawn(async move {
                    loop {
                        let next = rx.lock().await.recv().await;
                        let Some(slot) = next else { return };
                        node.metrics
                            .queue
                            .with_label_values(&[node.network_name(), &node.name])
                            .set(node.preload_tx.max_capacity() as f64 - node.preload_tx.capacity() as f64);
                        let _ = node.get_block(slot, true).await;
                    }
                });
            }
        }
        if let Some(mut rx) = self.validators_rx.lock().await.take() {
            let node = Arc::clone(self);
            self.spawn(async move {
                while let Some(state) = rx.recv().await {
                    let _ = node.get_validators(&state).await;
                }
            });
        }
        Ok(())
    }

    pub(crate) fn synced(&self) -> Result<()> {
        let syncing = self
            .syncing
            .read()
            .map_err(|_| anyhow!("lock poisoned"))?
            .clone()
            .ok_or_else(|| anyhow!("missing beacon node status sync state"))?;
        sync_gate(&syncing, self.clock()?.now().map_or(0, |s| s.as_u64()))?;
        self.meta()?;
        if self.node_version().is_empty() {
            bail!("node version is not available");
        }
        Ok(())
    }

    pub(crate) async fn lazy_load_block(&self, slot: u64) {
        if self.blocks.contains_key(&slot) {
            return;
        }
        let _ = self.preload_tx.send(slot).await;
    }

    pub(crate) async fn get_block(&self, slot: u64, preload: bool) -> Result<SharedBlock> {
        let labels = [self.network_name(), self.name.as_str()];
        self.metrics.fetched.with_label_values(&labels).inc();
        if let Some(b) = self.blocks.get(&slot).await {
            if preload {
                self.metrics.hit.with_label_values(&labels).inc();
            }
            return Ok(b);
        }
        if preload {
            self.metrics.miss.with_label_values(&labels).inc();
        }
        let res = self
            .blocks
            .try_get_with(slot, async {
                if let Some(content) = self.archive_slot(slot).await {
                    return Ok(content.block);
                }
                let _permit = self.fetch_sem.acquire().await?;
                let block = self.fetch_block(slot).await?;
                if block.is_none() {
                    self.confirm_missed_slot(slot).await?;
                }
                Ok::<_, anyhow::Error>(block)
            })
            .await;
        match res {
            Ok(b) => Ok(b),
            Err(e) => {
                if preload {
                    self.metrics.errors.with_label_values(&labels).inc();
                }
                Err(anyhow!("{e:#}"))
            }
        }
    }

    async fn fetch_block(&self, slot: u64) -> Result<SharedBlock> {
        let spec = Arc::clone(&self.meta()?.spec);
        let block = self
            .client
            .get_beacon_blocks_ssz::<E>(BlockId::Slot(Slot::new(slot)), &spec)
            .await
            .map_err(|e| match e.status().map(|s| s.as_u16()) {
                Some(503) => anyhow!("beacon node is syncing"),
                _ => err(e),
            })?;
        Ok(block.map(|mut block| {
            let root = block_root(&mut block);
            Arc::new(Block { block, root })
        }))
    }

    async fn confirm_missed_slot(&self, slot: u64) -> Result<()> {
        let lookahead = 2 * self.meta()?.slots_per_epoch;
        for next in slot + 1..=slot + lookahead {
            let Some(block) = self.fetch_block(next).await.with_context(|| {
                format!("failed to get block at slot {next} to confirm slot {slot} is empty")
            })?
            else {
                continue;
            };
            let parent_root = block.block.parent_root();
            self.blocks.insert(next, Some(block)).await;
            let parent = self
                .client
                .get_beacon_headers_block_id(BlockId::Root(parent_root))
                .await
                .map_err(err)
                .with_context(|| format!("failed to fetch block header {parent_root:?}"))?;
            let Some(parent) = parent else {
                bail!(
                    "beacon node has no block at slot {slot} nor the parent of the block at slot {next}: its block history does not reach slot {slot}"
                );
            };
            let parent_slot = parent.data.header.message.slot.as_u64();
            if parent_slot >= slot {
                bail!(
                    "beacon node has no block at slot {slot}, but the block at slot {next} builds on a block at slot {parent_slot}"
                );
            }
            return Ok(());
        }
        bail!(
            "beacon node has no block at slot {slot} nor in the {lookahead} slots after it to confirm the slot is empty"
        )
    }

    pub(crate) async fn fetch_beacon_committee(&self, epoch: u64) -> Result<Arc<Vec<CommitteeData>>> {
        if let Some(c) = self.committees.get(&epoch).await {
            return Ok(c);
        }
        let _guard = self.committee_lock.lock().await;
        if let Some(c) = self.committees.get(&epoch).await {
            return Ok(c);
        }
        let spe = self.meta()?.slots_per_epoch;
        let fetch = |state: u64| {
            self.client.get_beacon_states_committees(
                StateId::Slot(Slot::new(state)),
                None,
                None,
                Some(Epoch::new(epoch)),
            )
        };
        let committees = match fetch(epoch * spe).await {
            Ok(Some(r)) => r.data,
            _ => {
                fetch((epoch + 1) * spe)
                    .await
                    .map_err(err)?
                    .ok_or_else(|| anyhow!("beacon committees for epoch {epoch} not found"))?
                    .data
            }
        };
        let committees = Arc::new(committees);
        self.committees.insert(epoch, Arc::clone(&committees)).await;
        Ok(committees)
    }

    pub(crate) async fn get_validators(&self, state: &str) -> Result<Arc<Vec<ValidatorData>>> {
        if let Some(v) = self.validators.get(state).await {
            return Ok(v);
        }
        let res = self
            .validators
            .try_get_with(state.to_string(), async {
                let _permit = self.validators_sem.acquire().await?;
                Ok::<_, anyhow::Error>(Arc::new(self.fetch_validators(state).await?))
            })
            .await;
        res.map_err(|e| anyhow!("{e:#}"))
    }

    fn api_url(&self, path: &[&str]) -> Option<reqwest::Url> {
        let mut url = self.client.server().expose_full().clone();
        url.path_segments_mut().ok()?.pop_if_empty().extend(path);
        Some(url)
    }

    async fn fetch_validators(&self, state: &str) -> Result<Vec<ValidatorData>> {
        let id = StateId::from_str(state).map_err(|e| anyhow!(e))?;
        let url = self
            .api_url(&["eth", "v1", "beacon", "states", &id.to_string(), "validators"])
            .ok_or_else(|| anyhow!("invalid beacon node url"))?;
        let response = self
            .client
            .get_response(url, |b| b.accept(Accept::Json))
            .await
            .optional()
            .map_err(err)?
            .ok_or_else(|| anyhow!("validators for state {state} not found"))?;
        let body = SyncIoBridge::new(StreamReader::new(
            response.bytes_stream().map_err(std::io::Error::other),
        ));
        let decoded = tokio::task::spawn_blocking(move || {
            serde_json::from_reader::<_, GenericResponse<Vec<ValidatorData>>>(std::io::BufReader::new(body))
        })
        .await?;
        Ok(decoded
            .with_context(|| format!("failed to decode validators for state {state}"))?
            .data)
    }

    pub(crate) async fn lazy_load_validators(&self, state: String) {
        if self.validators.contains_key(&state) {
            return;
        }
        let _ = self.validators_tx.send(state).await;
    }

    pub(crate) async fn delete_validators(&self, state: &str) {
        self.validators.invalidate(state).await;
    }

    pub(crate) fn sync_committee_state_epoch(&self, epoch: u64) -> Result<u64> {
        let meta = self.meta()?;
        let altair = meta
            .fork_epoch("altair")
            .ok_or_else(|| anyhow!("failed to get altair fork epoch"))?;
        let per = meta.epochs_per_sync_committee_period;
        let start = epoch / per * per;
        Ok(if start < altair { altair } else { start })
    }
}

impl BeaconNode {
    fn labels(&self) -> [&str; 2] {
        [self.network_name(), self.name.as_str()]
    }

    // The beacon API 404s a withheld payload's envelope forever; a 404 for a revealed payload is an error.
    pub(crate) async fn execution_payload_envelope(&self, block_id: &str) -> Result<SharedEnvelope> {
        if let Some(e) = self.envelopes.get(block_id).await {
            return Ok(e);
        }
        self.envelopes
            .try_get_with(block_id.to_string(), async {
                if let Some(envelope) = self.envelope_from_archive(block_id).await {
                    return Ok(envelope);
                }
                self.fetch_envelope(block_id).await
            })
            .await
            .map_err(|e| anyhow!("{e:#}"))
    }

    fn archive_network(&self) -> String {
        if self.archive_network.is_empty() {
            self.network_name().to_string()
        } else {
            self.archive_network.clone()
        }
    }

    fn archive_chain(&self) -> Result<blockarchive::Chain> {
        let meta = self.meta()?;
        Ok(blockarchive::Chain {
            spec: Arc::clone(&meta.spec),
            slots_per_epoch: meta.slots_per_epoch,
            slots_per_era: meta
                .spec_u64("SLOTS_PER_HISTORICAL_ROOT")
                .ok_or_else(|| anyhow!("spec has no SLOTS_PER_HISTORICAL_ROOT"))?,
        })
    }

    async fn archive_slot(&self, slot: u64) -> Option<blockarchive::Slot> {
        let archive = self.archive.as_ref()?;
        let slots = match archive
            .slots(&self.archive_network(), || self.archive_chain(), slot)
            .await
        {
            Ok(slots) => slots?,
            Err(e) => {
                tracing::warn!(module = BEACON_MODULE, error = %e, slot, "Block archive fetch failed, falling back to beacon node");
                return None;
            }
        };
        for (s, content) in slots.iter() {
            self.blocks.insert(*s, content.block.clone()).await;
            if content.envelope_known {
                self.envelopes
                    .insert(s.to_string(), content.envelope.clone())
                    .await;
            }
        }
        slots.get(&slot).cloned()
    }

    async fn envelope_from_archive(&self, block_id: &str) -> Option<SharedEnvelope> {
        let archive = self.archive.as_ref()?;
        let slot = block_id.parse::<u64>().ok()?;
        match archive
            .has_envelopes(&self.archive_network(), || self.archive_chain(), slot)
            .await
        {
            Ok(true) => {}
            Ok(false) => return None,
            Err(e) => {
                tracing::warn!(module = BEACON_MODULE, error = %e, slot, "Block archive lookup failed, falling back to beacon node");
                return None;
            }
        }
        let content = self.archive_slot(slot).await?;
        content.envelope_known.then_some(content.envelope)
    }

    async fn fetch_envelope(&self, block_id: &str) -> Result<SharedEnvelope> {
        let url = self
            .api_url(&["eth", "v1", "beacon", "execution_payload_envelopes", block_id])
            .ok_or_else(|| anyhow!("invalid beacon node url"))?;
        let response = match self.client.get_response(url, |b| b.accept(Accept::Ssz)).await {
            Ok(r) => r,
            Err(e) if is_status(&e, &[404]) => {
                return match self.payload_withheld(block_id).await {
                    Ok(true) => {
                        tracing::info!(
                            module = BEACON_MODULE,
                            block_id,
                            "Execution payload envelope permanently absent: builder withheld the payload"
                        );
                        Ok(None)
                    }
                    Ok(false) => Err(err(e)),
                    Err(w) => Err(anyhow!(
                        "envelope absent and reveal status undetermined ({w:#}): {e}"
                    )),
                };
            }
            Err(e) => return Err(err(e)),
        };
        let version = consensus_version(&response);
        if version != "gloas" && version != "heze" {
            bail!("execution payload envelope not available for block version {version}");
        }
        let ssz = is_ssz(&response);
        let bytes = response.bytes().await?;
        let envelope = if ssz {
            SignedExecutionPayloadEnvelope::<E>::from_ssz_bytes(&bytes)
                .map_err(|e| anyhow!("failed to decode {version} signed execution payload envelope: {e:?}"))?
        } else {
            serde_json::from_slice::<GenericResponse<SignedExecutionPayloadEnvelope<E>>>(&bytes)
                .map_err(|e| anyhow!("failed to decode {version} signed execution payload envelope: {e}"))?
                .data
        };
        Ok(Some(Arc::new(envelope)))
    }

    // The next canonical block's bid builds on this block's promised block hash iff the payload was revealed,
    // and on its parent hash iff it was withheld.
    async fn payload_withheld(&self, block_id: &str) -> Result<bool> {
        let slot = if let Ok(slot) = block_id.parse::<u64>() {
            slot
        } else {
            let root =
                Hash256::from_str(block_id).map_err(|e| anyhow!("invalid block id {block_id}: {e}"))?;
            self.client
                .get_beacon_headers_block_id(BlockId::Root(root))
                .await
                .map_err(err)
                .with_context(|| format!("failed to get block {block_id}"))?
                .ok_or_else(|| anyhow!("no canonical block for id {block_id}"))?
                .data
                .header
                .message
                .slot
                .as_u64()
        };
        let block = self
            .get_block(slot, false)
            .await
            .with_context(|| format!("failed to get block {block_id}"))?
            .ok_or_else(|| anyhow!("no canonical block for id {block_id}"))?;
        let bid = gloas_bid(&block.block)?;
        let lookahead = 2 * self.meta()?.slots_per_epoch;
        for next in slot + 1..=slot + lookahead {
            let Some(next_block) = self
                .get_block(next, false)
                .await
                .with_context(|| format!("failed to get block at slot {next}"))?
            else {
                continue;
            };
            let next_bid = gloas_bid(&next_block.block)?;
            if next_bid.parent_block_hash == bid.block_hash {
                return Ok(false);
            }
            if next_bid.parent_block_hash == bid.parent_block_hash {
                return Ok(true);
            }
            bail!(
                "next bid parent block hash {:?} matches neither promised block hash {:?} nor parent {:?}",
                next_bid.parent_block_hash.into_root(),
                bid.block_hash.into_root(),
                bid.parent_block_hash.into_root()
            );
        }
        bail!("no canonical block within {lookahead} slots after slot {slot}")
    }

    pub(crate) async fn blobs(&self, block_id: &str) -> std::result::Result<Vec<Vec<u8>>, eth2::Error> {
        fetch_blobs(&self.client, block_id).await
    }

    async fn fetch_state(&self, state_id: &str, fork: &str) -> Result<BeaconState<E>> {
        let spec = Arc::clone(&self.meta()?.spec);
        let id = StateId::from_str(state_id).map_err(|e| anyhow!(e))?;
        let path = self.client.get_debug_beacon_states_path(id).map_err(err)?;
        let mut response = self
            .client
            .get_response(path, |b| b.accept(Accept::Ssz))
            .await
            .map_err(err)
            .with_context(|| format!("failed to open beacon state {state_id}"))?;
        let version = consensus_version(&response);
        if version != fork {
            bail!("beacon state {state_id} has consensus version {version:?}, expected {fork}");
        }
        let too_large =
            || anyhow!("beacon state {state_id} is larger than {MAX_BEACON_STATE_SSZ_SIZE} bytes");
        let size = response.content_length().unwrap_or(0);
        if size > MAX_BEACON_STATE_SSZ_SIZE as u64 {
            return Err(too_large());
        }
        let mut bytes = Vec::with_capacity(usize::try_from(size).unwrap_or(0));
        while let Some(chunk) = response
            .chunk()
            .await
            .with_context(|| format!("failed to read beacon state {state_id}"))?
        {
            if bytes.len() + chunk.len() > MAX_BEACON_STATE_SSZ_SIZE {
                return Err(too_large());
            }
            bytes.extend_from_slice(&chunk);
        }
        BeaconState::from_ssz_bytes(&bytes, &spec)
            .map_err(|e| anyhow!("failed to decode beacon state {state_id}: {e:?}"))
    }

    pub(crate) async fn gloas_epoch_state(&self, state_id: &str) -> Result<Arc<GloasEpochState>> {
        if let Some(s) = self.gloas_states.get(state_id).await {
            self.metrics.state_hit.with_label_values(&self.labels()).inc();
            return Ok(s);
        }
        self.gloas_states
            .try_get_with(state_id.to_string(), async {
                let _permit = self.state_sem.acquire().await?;
                let start = Instant::now();
                let state = self.fetch_state(state_id, "gloas").await?;
                let reduced = GloasEpochState::new(&state)
                    .with_context(|| format!("failed to decode beacon state {state_id}"))?;
                self.metrics
                    .state_fetch
                    .with_label_values(&self.labels())
                    .observe(start.elapsed().as_secs_f64());
                Ok::<_, anyhow::Error>(Arc::new(reduced))
            })
            .await
            .map_err(|e| anyhow!("{e:#}"))
    }

    pub(crate) async fn phase0_state(&self, state_id: &str) -> Result<BeaconState<E>> {
        let start = Instant::now();
        let state = self.fetch_state(state_id, "phase0").await?;
        self.metrics
            .state_fetch
            .with_label_values(&self.labels())
            .observe(start.elapsed().as_secs_f64());
        Ok(state)
    }
}

fn consensus_version(response: &reqwest::Response) -> String {
    response
        .headers()
        .get("Eth-Consensus-Version")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn is_ssz(response: &reqwest::Response) -> bool {
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/octet-stream"))
}

pub(crate) fn gloas_bid(block: &SignedBeaconBlock<E>) -> Result<&types::ExecutionPayloadBidGloas<E>> {
    match block {
        SignedBeaconBlock::Gloas(b) => Ok(&b.message.body.signed_execution_payload_bid.message),
        b if !b.fork_name_unchecked().gloas_enabled() => {
            bail!("block version {} predates gloas", b.fork_name_unchecked())
        }
        _ => bail!("gloas block is missing its execution payload bid"),
    }
}

fn canonical_block(client: BeaconNodeHttpClient) -> blockarchive::CanonicalBlock {
    Box::new(move |slot| {
        let client = client.clone();
        Box::pin(async move {
            let header = client
                .get_beacon_headers_block_id(BlockId::Slot(Slot::new(slot)))
                .await
                .map_err(err)
                .with_context(|| format!("failed to fetch block header at slot {slot}"))?;
            Ok(header.map(|h| blockarchive::BlockId {
                root: h.data.root,
                signature: h.data.header.signature.serialize().to_vec(),
            }))
        })
    })
}

// `ssz_types` hashes byte lists one byte at a time, so the transactions root is computed from whole
// transactions and spliced into the blinded block, whose root equals the full block's.
pub(crate) fn block_root(block: &mut SignedBeaconBlock<E>) -> Hash256 {
    let Some(transactions) = transactions_mut(block).map(std::mem::take) else {
        return block.canonical_root();
    };
    let mut blinded = block.clone_as_blinded();
    if let Some(root) = transactions_root_mut(&mut blinded) {
        *root = transactions_root(&transactions);
    }
    if let Some(slot) = transactions_mut(block) {
        *slot = transactions;
    }
    blinded.canonical_root()
}

fn transactions_mut(block: &mut SignedBeaconBlock<E>) -> Option<&mut Transactions<E>> {
    Some(match block {
        SignedBeaconBlock::Bellatrix(b) => {
            &mut b.message.body.execution_payload.execution_payload.transactions
        }
        SignedBeaconBlock::Capella(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        SignedBeaconBlock::Deneb(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        SignedBeaconBlock::Electra(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        SignedBeaconBlock::Fulu(b) => &mut b.message.body.execution_payload.execution_payload.transactions,
        _ => return None,
    })
}

fn transactions_root_mut(block: &mut SignedBlindedBeaconBlock<E>) -> Option<&mut Hash256> {
    Some(match block {
        SignedBlindedBeaconBlock::Bellatrix(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Capella(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Deneb(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Electra(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        SignedBlindedBeaconBlock::Fulu(b) => {
            &mut b
                .message
                .body
                .execution_payload
                .execution_payload_header
                .transactions_root
        }
        _ => return None,
    })
}

fn transactions_root(transactions: &Transactions<E>) -> Hash256 {
    let leaves = E::max_bytes_per_transaction().div_ceil(32);
    let roots: Vec<u8> = transactions
        .iter()
        .flat_map(|tx| tree_hash::mix_in_length(&tree_hash::merkle_root(tx, leaves), tx.len()).0)
        .collect();
    tree_hash::mix_in_length(
        &tree_hash::merkle_root(&roots, E::max_transactions_per_payload()),
        transactions.len(),
    )
}

#[expect(clippy::needless_pass_by_value, reason = "used as a map_err adapter")]
pub(crate) fn err(e: eth2::Error) -> anyhow::Error {
    anyhow!("{e}")
}

async fn fetch_blobs(
    client: &BeaconNodeHttpClient,
    block_id: &str,
) -> std::result::Result<Vec<Vec<u8>>, eth2::Error> {
    let mut url = client.server().expose_full().clone();
    url.path_segments_mut()
        .map_err(|()| eth2::Error::InvalidUrl(client.server().clone()))?
        .pop_if_empty()
        .extend(["eth", "v1", "beacon", "blobs", block_id]);
    let response = match client.get_response(url.clone(), |b| b.accept(Accept::Ssz)).await {
        Err(e) if is_status(&e, &[400, 406, 415, 500]) => {
            client.get_response(url, |b| b.accept(Accept::Json)).await?
        }
        other => other?,
    };
    let ssz = is_ssz(&response);
    let bytes = response.bytes().await?;
    if ssz {
        let size = E::bytes_per_blob();
        if bytes.len() % size != 0 {
            return Err(eth2::Error::InvalidSsz(ssz::DecodeError::InvalidByteLength {
                len: bytes.len(),
                expected: bytes.len() / size * size + size,
            }));
        }
        return Ok(bytes.chunks(size).map(<[u8]>::to_vec).collect());
    }
    let blobs: GenericResponse<Vec<String>> =
        serde_json::from_slice(&bytes).map_err(eth2::Error::InvalidJson)?;
    blobs
        .data
        .iter()
        .map(|b| {
            alloy_primitives::hex::decode(b)
                .map_err(|e| eth2::Error::InvalidSsz(ssz::DecodeError::BytesInvalid(e.to_string())))
        })
        .collect()
}

pub(crate) fn is_status(e: &eth2::Error, codes: &[u16]) -> bool {
    e.status().is_some_and(|s| codes.contains(&s.as_u16()))
}

fn sync_gate(syncing: &SyncingData, current_slot: u64) -> Result<()> {
    if syncing.is_syncing && syncing.sync_distance.as_u64() > 3 {
        bail!("beacon node is not synced");
    }
    let head = syncing.head_slot.as_u64();
    if current_slot.saturating_sub(head) > 32 {
        bail!("beacon node is too far behind head, head slot is {head}, current slot is {current_slot}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use bls::Signature;
    use types::{BeaconBlock, ForkName};

    use super::*;

    #[test]
    fn max_blobs_per_block_follows_the_forks_and_blob_schedule() {
        let raw: HashMap<String, Value> = serde_json::from_value(serde_json::json!({
            "DENEB_FORK_EPOCH": "1",
            "ELECTRA_FORK_EPOCH": "10",
            "FULU_FORK_EPOCH": "20",
            "MAX_BLOBS_PER_BLOCK": "6",
            "MAX_BLOBS_PER_BLOCK_ELECTRA": "9",
            "BLOB_SCHEDULE": [
                { "EPOCH": "30", "MAX_BLOBS_PER_BLOCK": "21" },
                { "EPOCH": "25", "MAX_BLOBS_PER_BLOCK": "15" },
            ],
        }))
        .unwrap_or_default();
        let mut spec = ChainSpec::mainnet();
        set_fork_epochs(&mut spec, &raw);
        let meta = Metadata {
            spec: Arc::new(spec),
            raw,
            genesis_time: 0,
            slot_duration: Duration::from_secs(12),
            slots_per_epoch: 32,
            epochs_per_sync_committee_period: 256,
            sync_committee_size: 512,
            deposit_chain_id: 1,
        };
        let max = |epoch| meta.max_blobs_per_block(Epoch::new(epoch));
        assert_eq!(
            [max(0), max(1), max(10), max(20), max(25), max(29), max(30)],
            [None, Some(6), Some(9), Some(9), Some(15), Some(15), Some(21)]
        );
    }

    fn syncing(is_syncing: bool, head_slot: u64, current_slot: u64) -> SyncingData {
        SyncingData {
            is_syncing,
            is_optimistic: false,
            el_offline: false,
            head_slot: Slot::new(head_slot),
            sync_distance: Slot::new(current_slot - head_slot),
        }
    }

    #[tokio::test]
    async fn blobs_are_read_as_json_when_the_node_refuses_ssz() {
        use axum::{
            Router,
            http::{HeaderMap, StatusCode, header::ACCEPT},
            routing::get,
        };
        let size = E::bytes_per_blob();
        let blob = |byte: u8| format!("0x{}", alloy_primitives::hex::encode(vec![byte; size]));
        let body = serde_json::json!({ "data": [blob(1), blob(2)] }).to_string();
        let app = Router::new().route(
            "/eth/v1/beacon/blobs/{block}",
            get(move |headers: HeaderMap| async move {
                if headers
                    .get(ACCEPT)
                    .is_some_and(|v| v.as_bytes().starts_with(b"application/octet-stream"))
                {
                    (
                        StatusCode::BAD_REQUEST,
                        r#"{"code":400,"message":"Too many elements for this collection type"}"#.to_string(),
                    )
                } else {
                    (StatusCode::OK, body)
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = BeaconNodeHttpClient::new(
            SensitiveUrl::parse(&format!("http://{addr}")).unwrap(),
            Timeouts::set_all(Duration::from_secs(5)),
        );
        let blobs = fetch_blobs(&client, "11718177").await.unwrap();
        assert_eq!(blobs, vec![vec![1; size], vec![2; size]]);
    }

    async fn mock_node(spec: Value) -> String {
        use axum::{Json, Router, routing::get};
        use serde_json::json;
        let app = Router::new()
            .route(
                "/eth/v1/config/spec",
                get(move || async move { Json(json!({ "data": spec })) }),
            )
            .route(
                "/eth/v1/beacon/genesis",
                get(|| async {
                    Json(json!({"data": {
                        "genesis_time": "1000",
                        "genesis_validators_root": format!("0x{}", "11".repeat(32)),
                        "genesis_fork_version": "0x00000000"
                    }}))
                }),
            )
            .route(
                "/eth/v1/node/version",
                get(|| async { Json(json!({"data": {"version": "Lighthouse/v8.3.3"}})) }),
            )
            .route(
                "/eth/v2/debug/beacon/states/{state}",
                get(|| async {
                    axum::response::Response::builder()
                        .header("Eth-Consensus-Version", "phase0")
                        .header("Content-Length", (MAX_BEACON_STATE_SSZ_SIZE + 1).to_string())
                        .body(axum::body::Body::from_stream(futures::stream::pending::<
                            std::result::Result<Vec<u8>, std::io::Error>,
                        >()))
                        .unwrap()
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn slot_times_follow_slot_duration_ms_when_seconds_per_slot_is_absent() {
        let address = mock_node(serde_json::json!({
            "SLOT_DURATION_MS": "6000",
            "SLOTS_PER_EPOCH": "32",
            "DEPOSIT_CHAIN_ID": "7",
        }))
        .await;
        let beacon = BeaconNode::new(
            "test",
            &BeaconConfig {
                address,
                ..Default::default()
            },
            &BlockArchiveConfig::default(),
            "devnet",
        )
        .unwrap();

        tokio::time::timeout(Duration::from_secs(5), beacon.start())
            .await
            .unwrap()
            .unwrap();

        assert_eq!(beacon.slot_start(3), Duration::from_secs(1018));
        assert_eq!(
            beacon.meta().unwrap().spec.get_slot_duration(),
            Duration::from_secs(6)
        );
    }

    #[tokio::test]
    async fn oversized_beacon_states_are_refused_before_reading_them() {
        let address = mock_node(serde_json::json!({
            "SECONDS_PER_SLOT": "12",
            "SLOTS_PER_EPOCH": "32",
            "DEPOSIT_CHAIN_ID": "7",
        }))
        .await;
        let beacon = BeaconNode::new(
            "test",
            &BeaconConfig {
                address,
                ..Default::default()
            },
            &BlockArchiveConfig::default(),
            "devnet",
        )
        .unwrap();
        tokio::time::timeout(Duration::from_secs(5), beacon.start())
            .await
            .unwrap()
            .unwrap();

        let err = tokio::time::timeout(Duration::from_secs(5), beacon.phase0_state("0"))
            .await
            .unwrap()
            .err()
            .map(|e| e.to_string());

        assert_eq!(
            err,
            Some(format!(
                "beacon state 0 is larger than {MAX_BEACON_STATE_SSZ_SIZE} bytes"
            ))
        );
    }

    #[tokio::test]
    async fn stop_ends_the_background_loops() {
        let address = mock_node(serde_json::json!({
            "SECONDS_PER_SLOT": "12",
            "SLOTS_PER_EPOCH": "32",
            "DEPOSIT_CHAIN_ID": "7",
        }))
        .await;
        let beacon = BeaconNode::new(
            "test",
            &BeaconConfig {
                address,
                ..Default::default()
            },
            &BlockArchiveConfig::default(),
            "devnet",
        )
        .unwrap();
        tokio::time::timeout(Duration::from_secs(5), beacon.start())
            .await
            .unwrap()
            .unwrap();
        assert!(Arc::strong_count(&beacon) > 1);

        beacon.stop().await;

        assert_eq!(Arc::strong_count(&beacon), 1);
    }

    #[test]
    fn sync_gate_passes_empty_slots_and_blocks_syncing_or_stalled_nodes() {
        let gate = |is_syncing, head, current| {
            sync_gate(&syncing(is_syncing, head, current), current).map_err(|e| e.to_string())
        };
        assert_eq!(gate(false, 4_506_790, 4_506_795), Ok(()));
        assert_eq!(gate(true, 4_506_790, 4_506_793), Ok(()));
        assert_eq!(
            gate(true, 4_506_790, 4_506_794),
            Err("beacon node is not synced".to_string())
        );
        assert_eq!(gate(false, 100, 132), Ok(()));
        assert_eq!(
            gate(false, 100, 133),
            Err("beacon node is too far behind head, head slot is 100, current slot is 133".to_string())
        );
    }

    #[test]
    fn block_root_matches_canonical_root_for_every_fork() {
        let txs: Vec<Vec<u8>> = vec![
            vec![],
            vec![1],
            vec![2; 31],
            vec![3; 32],
            vec![4; 33],
            vec![5; 1000],
        ];
        for fork in ForkName::list_all() {
            let spec = fork.make_genesis_spec(ChainSpec::mainnet());
            let mut block = SignedBeaconBlock::from_block(BeaconBlock::<E>::empty(&spec), Signature::empty());
            if let Some(list) = transactions_mut(&mut block) {
                *list = Transactions::<E>::new(txs.iter().map(|t| t.clone().try_into().unwrap()).collect())
                    .unwrap();
            }
            let original = block.clone();
            assert_eq!(block_root(&mut block), original.canonical_root(), "{fork}");
            assert_eq!(block, original, "{fork}");
        }
    }
}
