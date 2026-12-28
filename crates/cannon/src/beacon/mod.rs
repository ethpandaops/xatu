mod archive;
mod blobs;
mod blocks;
mod envelopes;
mod states;
#[cfg(test)]
mod tests;
mod validators;

use std::{
    collections::{HashMap, VecDeque},
    str::FromStr,
    sync::{Arc, OnceLock, RwLock},
    time::{Duration, SystemTime},
};

use anyhow::{Result, anyhow, bail};
use eth2::{
    BeaconNodeHttpClient,
    types::{CommitteeData, FinalityCheckpointsData, GenesisData, StateId, SyncingData},
};
use moka::{future::Cache, policy::EvictionPolicy};
use prometheus::{CounterVec, GaugeVec, HistogramVec};
use serde::Deserialize as _;
use serde_json::Value;
use tokio::sync::{Mutex, Semaphore, mpsc};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tree_hash::TreeHash;
use types::{BlobSchedule, ChainSpec, Epoch, Hash256, MainnetEthSpec};
use xatu_common::metrics;
use xatu_ethereum::{
    beacon::{self as eth_beacon, ChainConfig, error, spec_u64},
    beacon_block::{SignedBlock, SignedEnvelope},
    wallclock::Wallclock,
};

use crate::{
    blockarchive::{self, Archive},
    config::{BeaconConfig, BlockArchiveConfig},
    gloas::GloasEpochState,
    location::ChainKey,
};

#[cfg(test)]
pub(crate) use self::validators::Validator;
use self::{
    archive::canonical_block,
    blocks::SlotGap,
    validators::{COMMITTEE_CACHE_BYTES, committee_weight},
};
pub(crate) use self::{
    blocks::{block_root, get_block_ssz},
    envelopes::gloas_bid,
    validators::ValidatorData,
};

pub(crate) type E = MainnetEthSpec;

pub(crate) struct Block {
    pub(crate) block: SignedBlock<E>,
    pub(crate) root: Hash256,
}

impl Block {
    pub(crate) fn new(block: SignedBlock<E>) -> Self {
        match block {
            SignedBlock::Lighthouse(mut b) => {
                let root = block_root(&mut b);
                Self {
                    block: SignedBlock::Lighthouse(b),
                    root,
                }
            }
            SignedBlock::Heze(b) => Self {
                root: b.message.tree_hash_root(),
                block: SignedBlock::Heze(b),
            },
        }
    }
}

pub(crate) type SharedBlock = Option<Arc<Block>>;

pub(crate) type SharedEnvelope = Option<Arc<SignedEnvelope<E>>>;

pub(crate) struct Metadata {
    pub(crate) spec: Arc<ChainSpec>,
    pub(crate) raw: HashMap<String, Value>,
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

fn set_fork_epochs(spec: &mut ChainSpec, raw: &HashMap<String, Value>) {
    let fork = |name: &str| spec_u64(raw, &format!("{name}_FORK_EPOCH")).map(Epoch::new);
    spec.altair_fork_epoch = fork("ALTAIR");
    spec.bellatrix_fork_epoch = fork("BELLATRIX");
    spec.capella_fork_epoch = fork("CAPELLA");
    spec.deneb_fork_epoch = fork("DENEB");
    spec.electra_fork_epoch = fork("ELECTRA");
    spec.fulu_fork_epoch = fork("FULU");
    spec.gloas_fork_epoch = fork("GLOAS");
    spec.izar_fork_epoch = fork("PQ");
    spec.heze_fork_epoch = fork("HEZE");
}

const BEACON_MODULE: &str = "cannon/ethereum/beacon";
const METADATA_MODULE: &str = "cannon/ethereum/metadata";

pub(crate) struct Network {
    pub(crate) name: String,
    pub(crate) id: u64,
    pub(crate) chain: ChainKey,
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
    wallclock: OnceLock<Wallclock>,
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
    slot_gaps: std::sync::Mutex<VecDeque<SlotGap>>,
    tasks: TaskTracker,
    stopping: CancellationToken,
}

impl BeaconNode {
    pub(super) fn labels(&self) -> [&str; 2] {
        [self.network_name(), self.name.as_str()]
    }

    pub(crate) fn new(
        name: &str,
        cfg: &BeaconConfig,
        archive: &BlockArchiveConfig,
        override_network_name: &str,
    ) -> Result<Arc<Self>> {
        let url = eth_beacon::parse_address(&cfg.address)?;
        let mut headers = reqwest::header::HeaderMap::new();
        for (k, v) in &cfg.headers {
            headers.insert(
                reqwest::header::HeaderName::from_str(k)?,
                reqwest::header::HeaderValue::from_str(v)?,
            );
        }
        let http = reqwest::Client::builder().default_headers(headers).build()?;
        let client = eth_beacon::client(url, http, Duration::from_secs(360));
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
            wallclock: OnceLock::new(),
            node_version: RwLock::new(String::new()),
            finality: RwLock::new(None),
            syncing: RwLock::new(None),
            blocks,
            fetch_sem: Semaphore::new(cfg.block_preload_workers.max(1) as usize),
            preload_tx,
            preload_rx: Mutex::new(Some(preload_rx)),
            committees: Cache::builder()
                .weigher(|_, committees: &Arc<Vec<CommitteeData>>| committee_weight(committees))
                .max_capacity(COMMITTEE_CACHE_BYTES)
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
                .eviction_policy(EvictionPolicy::lru())
                .build(),
            gloas_states: Cache::builder()
                .max_capacity(8)
                .time_to_live(Duration::from_mins(5))
                .build(),
            state_sem: Semaphore::new(1),
            metrics: Metrics::new(),
            archive,
            archive_network,
            slot_gaps: std::sync::Mutex::new(VecDeque::new()),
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
            chain: ChainKey::NONE,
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

    fn wallclock(&self) -> Result<&Wallclock> {
        self.wallclock.get().ok_or_else(|| anyhow!("missing wallclock"))
    }

    pub(crate) fn current_epoch(&self) -> u64 {
        self.wallclock().map_or(0, Wallclock::current_epoch)
    }

    pub(crate) fn epoch_at(&self, t: SystemTime) -> Result<u64> {
        Ok(self.wallclock()?.epoch_at(t))
    }

    pub(crate) fn slot_at(&self, t: SystemTime) -> Result<u64> {
        Ok(self.wallclock()?.slot_at(t))
    }

    pub(crate) fn slot_start(&self, slot: u64) -> Duration {
        self.wallclock().map_or(Duration::ZERO, |w| w.slot_offset(slot))
    }

    pub(crate) fn epoch_start(&self, epoch: u64) -> Duration {
        self.wallclock().map_or(Duration::ZERO, |w| w.epoch_offset(epoch))
    }

    pub(crate) fn duration_to_next_epoch(&self) -> Duration {
        self.wallclock()
            .ok()
            .and_then(Wallclock::duration_to_next_epoch)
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
        let mut raw: HashMap<String, Value> = self.client.get_config_spec().await.map_err(error)?.data;
        eth_beacon::add_fork_aliases(&mut raw);
        let genesis: GenesisData = self.client.get_beacon_genesis().await.map_err(error)?.data;
        let version = self.client.get_node_version().await.map_err(error)?.data.version;
        let ChainConfig {
            slot_duration,
            slots_per_epoch,
            deposit_chain_id,
        } = ChainConfig::from_spec(&raw)?;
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
            slots_per_epoch,
            epochs_per_sync_committee_period: spec_u64(&raw, "EPOCHS_PER_SYNC_COMMITTEE_PERIOD")
                .unwrap_or(256),
            sync_committee_size: spec_u64(&raw, "SYNC_COMMITTEE_SIZE").unwrap_or(512),
            deposit_chain_id,
            raw,
        };
        if version.is_empty() {
            bail!("node version is not available");
        }
        *self.node_version.write().map_err(|_| anyhow!("lock poisoned"))? = version;
        if self.wallclock.get().is_none() {
            let _ = self.wallclock.set(
                Wallclock::new(genesis.genesis_time, slot_duration, slots_per_epoch).saturate_slot_starts(),
            );
        }
        if self.network.get().is_none() {
            let name = if self.override_network_name.is_empty() {
                eth_beacon::known_network(genesis.genesis_validators_root)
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
                chain: ChainKey::new(
                    meta.deposit_chain_id,
                    genesis.genesis_time,
                    genesis.genesis_validators_root,
                ),
            });
        }
        *self.meta.write().map_err(|_| anyhow!("lock poisoned"))? = Some(Arc::new(meta));
        Ok(())
    }

    async fn refresh_spec(&self) -> Result<()> {
        let mut raw: HashMap<String, Value> = self.client.get_config_spec().await.map_err(error)?.data;
        eth_beacon::add_fork_aliases(&mut raw);
        let current = self.meta()?;
        let mut spec = (*current.spec).clone();
        set_fork_epochs(&mut spec, &raw);
        let meta = Metadata {
            spec: Arc::new(spec),
            raw,
            slots_per_epoch: current.slots_per_epoch,
            epochs_per_sync_committee_period: current.epochs_per_sync_committee_period,
            sync_committee_size: current.sync_committee_size,
            deposit_chain_id: current.deposit_chain_id,
        };
        *self.meta.write().map_err(|_| anyhow!("lock poisoned"))? = Some(Arc::new(meta));
        Ok(())
    }

    async fn refresh_syncing(&self) -> Result<()> {
        let data = self.client.get_node_syncing().await.map_err(error)?.data;
        *self.syncing.write().map_err(|_| anyhow!("lock poisoned"))? = Some(data);
        Ok(())
    }

    async fn refresh_finality(&self) -> Result<()> {
        let data = self
            .client
            .get_beacon_states_finality_checkpoints(StateId::Head)
            .await
            .map_err(error)?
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
        self.tasks
            .spawn(xatu_common::logging::in_task_context(async move {
                tokio::select! {
                    () = stopping.cancelled() => {}
                    () = fut => {}
                }
            }));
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
        sync_gate(&syncing, self.wallclock()?.current_slot())?;
        self.meta()?;
        if self.node_version().is_empty() {
            bail!("node version is not available");
        }
        Ok(())
    }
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
