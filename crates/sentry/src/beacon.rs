use std::{
    collections::HashMap,
    str::FromStr,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use eth2::{
    BeaconNodeHttpClient, Timeouts,
    types::{CommitteeData, GenesisData, ProposerData, StateId},
};
use parking_lot::RwLock;
use sensitive_url::SensitiveUrl;
use serde::de::DeserializeOwned;
use sha2::Digest;
use tokio::sync::{Mutex, Notify, mpsc};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use types::Epoch;

use crate::{
    config::EthereumConfig,
    wallclock::{Clock, Wallclock},
};
use xatu_common::duration;

pub(crate) type Spec = types::MainnetEthSpec;

const DUTIES_TTL: Duration = Duration::from_hours(1);

const FORK_ORDER: &[&str] = &[
    "phase0",
    "altair",
    "bellatrix",
    "capella",
    "deneb",
    "electra",
    "fulu",
    "gloas",
    "heze",
];

#[derive(Debug, Clone)]
pub(crate) struct ChainSpec {
    pub(crate) seconds_per_slot: Duration,
    pub(crate) slots_per_epoch: u64,
    pub(crate) deposit_chain_id: u64,
    pub(crate) fork_epochs: HashMap<String, u64>,
}

impl ChainSpec {
    fn parse(raw: &HashMap<String, serde_json::Value>) -> Result<Self> {
        let num = |k: &str| -> Option<u64> {
            match raw.get(k)? {
                serde_json::Value::String(s) => s.parse().ok(),
                serde_json::Value::Number(n) => n.as_u64(),
                _ => None,
            }
        };
        let seconds_per_slot = num("SECONDS_PER_SLOT")
            .map(Duration::from_secs)
            .or_else(|| num("SLOT_DURATION_MS").map(Duration::from_millis))
            .ok_or_else(|| anyhow!("spec has no SECONDS_PER_SLOT"))?;
        let slots_per_epoch = num("SLOTS_PER_EPOCH").ok_or_else(|| anyhow!("spec has no SLOTS_PER_EPOCH"))?;
        let fork_epochs = raw
            .keys()
            .filter_map(|k| {
                let name = k.strip_suffix("_FORK_EPOCH")?;
                Some((name.to_lowercase(), num(k)?))
            })
            .collect();
        Ok(Self {
            seconds_per_slot,
            slots_per_epoch,
            deposit_chain_id: num("DEPOSIT_CHAIN_ID").unwrap_or_default(),
            fork_epochs,
        })
    }

    pub(crate) fn gloas_active_at(&self, epoch: u64) -> Result<bool> {
        let current = FORK_ORDER
            .iter()
            .rposition(|f| self.fork_epochs.get(*f).is_some_and(|e| *e <= epoch))
            .ok_or_else(|| anyhow!("no active fork"))?;
        Ok(current
            >= FORK_ORDER
                .iter()
                .position(|f| *f == "gloas")
                .unwrap_or(usize::MAX))
    }
}

pub(crate) const NETWORK_NAME_NONE: &str = "none";
pub(crate) const NETWORK_NAME_UNKNOWN: &str = "unknown";

#[derive(Debug, Clone)]
pub(crate) struct Network {
    pub(crate) name: String,
    pub(crate) id: u64,
}

#[derive(Debug, Clone)]
struct Metadata {
    genesis: Option<GenesisData>,
    spec: Option<ChainSpec>,
    network: Network,
    node_version: String,
    node_id_hash: String,
    identity: bool,
}

pub(crate) struct EpochCommittees {
    pub(crate) list: Vec<CommitteeData>,
    by_slot_index: HashMap<(u64, u64), usize>,
}

impl EpochCommittees {
    fn new(list: Vec<CommitteeData>) -> Self {
        let by_slot_index = list
            .iter()
            .enumerate()
            .map(|(i, c)| ((c.slot.as_u64(), c.index), i))
            .collect();
        Self { list, by_slot_index }
    }

    pub(crate) fn validator_index(&self, slot: u64, index: u64, position: u64) -> Option<u64> {
        let c = &self.list[*self.by_slot_index.get(&(slot, index))?];
        c.validators.get(position as usize).copied()
    }
}

pub(crate) enum DutyUpdate {
    Committees(u64, Arc<EpochCommittees>),
    Proposers(Arc<Vec<ProposerData>>),
}

type Duties<V> = moka::sync::Cache<u64, Arc<V>>;

fn duties<V: Send + Sync + 'static>() -> Duties<V> {
    moka::sync::Cache::builder().time_to_live(DUTIES_TTL).build()
}

pub(crate) struct BeaconNode {
    pub(crate) client: BeaconNodeHttpClient,
    pub(crate) http: reqwest::Client,
    base: String,
    override_network_name: String,
    meta: RwLock<Metadata>,
    clock: Clock,
    wallclock: OnceLock<Arc<Wallclock>>,
    healthy: AtomicBool,
    successes: AtomicU32,
    failures: AtomicU32,
    syncing: RwLock<Option<bool>>,
    first_healthy: Notify,
    tasks: TaskTracker,
    stopping: CancellationToken,
    committees_enabled: bool,
    proposers_enabled: bool,
    committees: Duties<EpochCommittees>,
    proposers: Duties<Vec<ProposerData>>,
    committee_lock: Mutex<()>,
    proposer_lock: Mutex<()>,
    last_sync_state: AtomicBool,
    duty_tx: mpsc::UnboundedSender<DutyUpdate>,
}

impl BeaconNode {
    pub(crate) fn new(
        config: &EthereumConfig,
        committees_enabled: bool,
        proposers_enabled: bool,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<DutyUpdate>)> {
        Self::with_clock(config, committees_enabled, proposers_enabled, Clock::System)
    }

    pub(crate) fn with_clock(
        config: &EthereumConfig,
        committees_enabled: bool,
        proposers_enabled: bool,
        clock: Clock,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<DutyUpdate>)> {
        let mut headers = reqwest::header::HeaderMap::new();
        for (k, v) in &config.beacon_node_headers {
            headers.insert(
                reqwest::header::HeaderName::from_str(k).context("invalid beacon node header name")?,
                reqwest::header::HeaderValue::from_str(v).context("invalid beacon node header value")?,
            );
        }
        let http = reqwest::Client::builder()
            .default_headers(headers)
            .build()
            .context("building beacon node http client")?;
        let url = SensitiveUrl::parse(&config.beacon_node_address)
            .map_err(|e| anyhow!("invalid beacon node address: {e:?}"))?;
        let client = BeaconNodeHttpClient::from_components(
            url,
            http.clone(),
            Timeouts::set_all(Duration::from_secs(600)),
        );
        let (duty_tx, duty_rx) = mpsc::unbounded_channel();
        Ok((
            Arc::new(Self {
                client,
                http,
                base: config.beacon_node_address.trim_end_matches('/').to_string(),
                override_network_name: config.override_network_name.clone(),
                meta: RwLock::new(Metadata {
                    genesis: None,
                    spec: None,
                    network: Network {
                        name: NETWORK_NAME_NONE.to_string(),
                        id: 0,
                    },
                    node_version: String::new(),
                    node_id_hash: String::new(),
                    identity: false,
                }),
                clock,
                wallclock: OnceLock::new(),
                healthy: AtomicBool::new(false),
                successes: AtomicU32::new(0),
                failures: AtomicU32::new(0),
                syncing: RwLock::new(None),
                first_healthy: Notify::new(),
                tasks: TaskTracker::new(),
                stopping: CancellationToken::new(),
                committees_enabled,
                proposers_enabled,
                committees: duties(),
                proposers: duties(),
                committee_lock: Mutex::new(()),
                proposer_lock: Mutex::new(()),
                last_sync_state: AtomicBool::new(false),
                duty_tx,
            }),
            duty_rx,
        ))
    }

    fn meta(&self) -> parking_lot::RwLockReadGuard<'_, Metadata> {
        self.meta.read()
    }

    fn meta_mut(&self) -> parking_lot::RwLockWriteGuard<'_, Metadata> {
        self.meta.write()
    }

    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub(crate) async fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let rsp = self
            .client
            .get_response(self.url(path), |b| b.header("Accept", "application/json"))
            .await
            .map_err(lh)?;
        Ok(rsp.json().await?)
    }

    pub(crate) fn wallclock(&self) -> Option<&Arc<Wallclock>> {
        self.wallclock.get()
    }

    pub(crate) fn network(&self) -> Network {
        self.meta().network.clone()
    }

    pub(crate) fn node_version(&self) -> String {
        self.meta().node_version.clone()
    }

    pub(crate) fn node_id_hash(&self) -> Result<String> {
        let h = self.meta().node_id_hash.clone();
        if h.is_empty() {
            bail!("node ID hash is not available");
        }
        Ok(h)
    }

    pub(crate) fn spec(&self) -> Option<ChainSpec> {
        self.meta().spec.clone()
    }

    pub(crate) fn healthy(&self) -> bool {
        self.healthy.load(Ordering::Relaxed)
    }

    pub(crate) fn syncing(&self) -> Option<bool> {
        *self.syncing.read()
    }

    async fn fetch_spec(&self) -> Result<()> {
        let raw = self
            .client
            .get_config_spec::<HashMap<String, serde_json::Value>>()
            .await
            .map_err(lh)?;
        let spec = ChainSpec::parse(&raw.data)?;
        self.meta_mut().spec = Some(spec);
        Ok(())
    }

    async fn fetch_genesis(&self) -> Result<()> {
        let g = self.client.get_beacon_genesis().await.map_err(lh)?.data;
        self.meta_mut().genesis = Some(g);
        Ok(())
    }

    pub(crate) async fn fetch_node_version(&self) -> Result<()> {
        let v = self.client.get_node_version().await.map_err(lh)?.data.version;
        self.meta_mut().node_version = v;
        Ok(())
    }

    async fn derive_node_identity(&self) -> Result<()> {
        #[derive(serde::Deserialize)]
        struct Identity {
            enr: String,
        }
        #[derive(serde::Deserialize)]
        struct Rsp {
            data: Identity,
        }
        if !self.healthy() {
            bail!("beacon is not healthy");
        }
        let rsp: Rsp = self.get_json("/eth/v1/node/identity").await?;
        let enr =
            enr::Enr::<enr::k256::ecdsa::SigningKey>::from_str(&rsp.data.enr).map_err(|e| anyhow!("{e}"))?;
        let node_id = hex::encode(enr.node_id().raw());
        let hash = hex::encode(sha2::Sha256::digest(node_id.as_bytes()));
        let mut m = self.meta_mut();
        m.identity = true;
        m.node_id_hash = hash[..10].to_string();
        Ok(())
    }

    fn derive_network(&self) -> Result<()> {
        let mut m = self.meta_mut();
        let genesis = m
            .genesis
            .as_ref()
            .ok_or_else(|| anyhow!("genesis is not available"))?;
        let root = format!("{:?}", genesis.genesis_validators_root);
        let (id, name) = xatu_common::networks::from_genesis_root(&root).unwrap_or((0, NETWORK_NAME_UNKNOWN));
        let mut network = Network {
            name: name.to_string(),
            id,
        };
        if !self.override_network_name.is_empty() {
            network.name.clone_from(&self.override_network_name);
            network.id = m.spec.as_ref().map_or(0, |s| s.deposit_chain_id);
        }
        if network.name != m.network.name {
            tracing::info!(module = "sentry/ethereum/metadata", name = %network.name, id = network.id, "Detected ethereum network");
        }
        m.network = network;
        Ok(())
    }

    fn ensure_wallclock(&self) {
        if self.wallclock.get().is_some() {
            return;
        }
        let m = self.meta();
        if let (Some(g), Some(s)) = (&m.genesis, &m.spec) {
            let _ = self.wallclock.set(Arc::new(Wallclock::with_clock(
                g.genesis_time,
                s.seconds_per_slot,
                s.slots_per_epoch,
                self.clock,
            )));
        }
    }

    pub(crate) async fn refresh_all(&self) {
        if let Err(e) = self.fetch_spec().await {
            tracing::warn!(module = "sentry/ethereum/metadata", error = %e, "Failed to fetch spec for refresh");
        }
        if let Err(e) = self.fetch_genesis().await {
            tracing::warn!(module = "sentry/ethereum/metadata", error = %e, "Failed to fetch genesis for refresh");
        }
        if let Err(e) = self.derive_node_identity().await {
            tracing::warn!(module = "sentry/ethereum/metadata", error = %e, "Failed to derive node identity");
        }
        self.ensure_wallclock();
        if let Err(e) = self.derive_network() {
            tracing::warn!(module = "sentry/ethereum/metadata", error = %e, "Failed to derive network name for refresh");
        }
    }

    pub(crate) fn metadata_ready(&self) -> Result<()> {
        let m = self.meta();
        if m.genesis.is_none() {
            bail!("genesis is not available");
        }
        if m.spec.is_none() {
            bail!("spec is not available");
        }
        if m.node_version.is_empty() {
            bail!("node version is not available");
        }
        if m.network.name == NETWORK_NAME_NONE {
            bail!("network name is not available");
        }
        if self.wallclock.get().is_none() {
            bail!("wallclock is not available");
        }
        if !m.identity {
            bail!("node identity is not available");
        }
        Ok(())
    }

    pub(crate) fn duties_ready(&self) -> Result<()> {
        if !self.committees_enabled {
            return Ok(());
        }
        let epoch = self.wallclock().map_or(0, |w| w.current_epoch());
        if self.committees.get(&epoch).is_none() {
            bail!("duties for epoch {epoch} are not ready");
        }
        Ok(())
    }

    pub(crate) fn synced(&self) -> Result<()> {
        if self.wallclock.get().is_none() {
            bail!("missing wallclock");
        }
        self.metadata_ready()
            .map_err(|e| anyhow!("service metadata is not ready: {e}"))?;
        self.duties_ready()
            .map_err(|e| anyhow!("service duties is not ready: {e}"))?;
        Ok(())
    }

    pub(crate) async fn bootstrap(&self) {
        let mut failures = 0u32;
        loop {
            match (self.fetch_spec().await, self.fetch_genesis().await) {
                (Ok(()), Ok(())) => break,
                (Err(e), _) | (_, Err(e)) => {
                    failures += 1;
                    let wait = Duration::from_secs(u64::from(failures) * 5).min(Duration::from_secs(300));
                    tracing::error!(
                        module = "consensus/beacon",
                        error = %e,
                        "failed to bootstrap node.. will retry in {}",
                        duration::format(wait)
                    );
                    tokio::time::sleep(wait).await;
                }
            }
        }
        self.ensure_wallclock();
        if let Err(e) = self.fetch_node_version().await {
            tracing::debug!(module = "consensus/beacon", error = %e, "Failed to fetch node version");
        }
    }

    async fn health_check(&self) {
        match self.client.get_node_syncing().await {
            Ok(_) => {
                self.failures.store(0, Ordering::Relaxed);
                self.successes.fetch_add(1, Ordering::Relaxed);
                if !self.healthy.swap(true, Ordering::Relaxed) {
                    self.first_healthy.notify_one();
                }
            }
            Err(e) => {
                self.successes.store(0, Ordering::Relaxed);
                if self.failures.fetch_add(1, Ordering::Relaxed) + 1 >= 3 {
                    self.healthy.store(false, Ordering::Relaxed);
                }
                tracing::debug!(module = "consensus/beacon", error = %e, "Beacon node health check failed");
            }
        }
    }

    async fn fetch_sync_status(self: &Arc<Self>) {
        match self.client.get_node_syncing().await {
            Ok(rsp) => {
                let is_syncing = rsp.data.is_syncing;
                *self.syncing.write() = Some(is_syncing);
                if self.committees_enabled && is_syncing != self.last_sync_state.load(Ordering::Relaxed) {
                    tracing::info!(
                        module = "sentry/ethereum/duties",
                        is_syncing,
                        "Sync status changed - refetching beacon committees"
                    );
                    if let Err(e) = self.fetch_required_epoch_duties(true).await {
                        tracing::warn!(module = "sentry/ethereum/duties", error = %e, is_syncing, "Failed to fetch required epoch duties after a sync status change");
                    }
                }
                self.last_sync_state.store(is_syncing, Ordering::Relaxed);
            }
            Err(e) => tracing::debug!(module = "consensus/beacon", error = %e, "Failed to fetch sync status"),
        }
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

    /// Stops the pollers, watchers and fetches the node runs in the background, and waits for them.
    pub(crate) async fn stop(&self) {
        self.stopping.cancel();
        self.tasks.close();
        self.tasks.wait().await;
    }

    pub(crate) fn spawn_pollers(self: &Arc<Self>) {
        let me = self.clone();
        self.spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(3));
            loop {
                t.tick().await;
                me.health_check().await;
            }
        });
        let me = self.clone();
        self.spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(15));
            loop {
                t.tick().await;
                me.fetch_sync_status().await;
            }
        });
        let me = self.clone();
        self.spawn(async move {
            let mut t = tokio::time::interval(Duration::from_mins(15));
            loop {
                t.tick().await;
                if let Err(e) = me.fetch_node_version().await {
                    tracing::debug!(module = "consensus/beacon", error = %e, "Failed to fetch node version");
                }
            }
        });
        if let Some(w) = self.wallclock().cloned() {
            self.spawn(async move { w.run().await });
        }
    }

    pub(crate) async fn start_services(self: &Arc<Self>) -> Result<()> {
        tokio::time::timeout(Duration::from_secs(600), self.first_healthy.notified())
            .await
            .map_err(|_| anyhow!("upstream beacon node is not healthy. check your configuration."))?;
        tracing::info!(
            module = "sentry/ethereum/beacon",
            "Upstream beacon node is healthy"
        );

        tracing::info!(
            module = "sentry/ethereum/beacon",
            service = "metadata",
            "Starting service"
        );
        tracing::info!(
            module = "sentry/ethereum/beacon",
            service = "metadata",
            "Waiting for service to be ready"
        );
        let mut backoff = Backoff::new();
        loop {
            self.refresh_all().await;
            match self.metadata_ready() {
                Ok(()) => break,
                Err(e) => {
                    let wait = backoff.next();
                    tracing::warn!(
                        module = "sentry/ethereum/metadata",
                        error = %e,
                        "Failed to refresh metadata, retrying in {}",
                        duration::format(wait)
                    );
                    tokio::time::sleep(wait).await;
                }
            }
        }
        tracing::info!(module = "sentry/ethereum/metadata", "Metadata service is ready");
        tracing::info!(
            module = "sentry/ethereum/beacon",
            service = "metadata",
            "Service is ready"
        );
        let me = self.clone();
        self.spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(300));
            t.tick().await;
            loop {
                t.tick().await;
                me.refresh_all().await;
            }
        });

        tracing::info!(
            module = "sentry/ethereum/beacon",
            service = "duties",
            "Starting service"
        );
        tracing::info!(
            module = "sentry/ethereum/duties",
            proposer_duties_enabled = self.proposers_enabled,
            beacon_committees_enabled = self.committees_enabled,
            "Starting duties service"
        );
        if self.proposers_enabled || self.committees_enabled {
            tracing::info!(
                module = "sentry/ethereum/beacon",
                service = "duties",
                "Waiting for service to be ready"
            );
            let mut backoff = Backoff::new();
            loop {
                let res = async {
                    self.fetch_required_epoch_duties(false).await?;
                    self.fetch_current_proposer_duties().await;
                    self.fetch_nice_to_have_epoch_duties().await;
                    self.duties_ready()
                }
                .await;
                match res {
                    Ok(()) => break,
                    Err(e) => {
                        let wait = backoff.next();
                        tracing::warn!(
                            module = "sentry/ethereum/duties",
                            error = %e,
                            "Failed to fetch epoch duties, retrying in {}",
                            duration::format(wait)
                        );
                        tokio::time::sleep(wait).await;
                    }
                }
            }
            self.spawn_epoch_watchers();
        } else {
            tracing::info!(module = "sentry/ethereum/duties", "Duties service is disabled");
            tracing::info!(
                module = "sentry/ethereum/beacon",
                service = "duties",
                "Waiting for service to be ready"
            );
        }
        tracing::info!(
            module = "sentry/ethereum/beacon",
            service = "duties",
            "Service is ready"
        );
        tracing::info!(module = "sentry/ethereum/beacon", "All services are ready");
        Ok(())
    }

    fn spawn_epoch_watchers(self: &Arc<Self>) {
        let Some(w) = self.wallclock().cloned() else {
            return;
        };
        let started = w.current_epoch();
        if self.committees_enabled {
            self.prefetch_next_epoch_committees(&w, started, false);
        }
        let me = self.clone();
        self.spawn(async move {
            let mut rx = w.subscribe();
            let mut last_epoch = None;
            loop {
                let slot = match rx.recv().await {
                    Ok(s) => s,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                let epoch = w.epoch_of_slot(slot);
                let new_epoch = last_epoch.map_or(
                    epoch > started || slot % w.slots_per_epoch() == 0,
                    |last| epoch > last,
                );
                if new_epoch || last_epoch.is_none() {
                    last_epoch = Some(epoch);
                }
                if !new_epoch {
                    continue;
                }
                if me.committees_enabled {
                    let m = me.clone();
                    let wc = w.clone();
                    me.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(500)).await;
                        let mut backoff = Backoff::up_to(DUTY_RETRY_MAX);
                        while let Err(e) = m.fetch_required_epoch_duties(true).await {
                            tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch required epoch duties after an epoch change");
                            if wc.current_epoch() != epoch || m.duties_ready().is_ok() {
                                break;
                            }
                            tokio::time::sleep(backoff.next()).await;
                        }
                        tokio::time::sleep(Duration::from_secs(15)).await;
                        m.fetch_nice_to_have_epoch_duties().await;
                    });
                    me.prefetch_next_epoch_committees(&w, epoch, true);
                }
                if me.proposers_enabled {
                    let m = me.clone();
                    let wc = w.clone();
                    me.spawn(async move {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let mut backoff = Backoff::up_to(DUTY_RETRY_MAX);
                        loop {
                            if m.duties_ready().is_ok() {
                                match m.fetch_proposer_duties(epoch, true).await {
                                    Ok(()) => break,
                                    Err(e) => {
                                        tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch proposer duties");
                                    }
                                }
                            }
                            if wc.current_epoch() != epoch {
                                break;
                            }
                            tokio::time::sleep(backoff.next()).await;
                        }
                    });
                }
            }
        });
    }

    fn prefetch_next_epoch_committees(self: &Arc<Self>, w: &Arc<Wallclock>, epoch: u64, announce: bool) {
        let m = self.clone();
        let w = w.clone();
        self.spawn(async move {
            let ends_in = w
                .epoch_start(epoch + 1)
                .duration_since(w.now())
                .unwrap_or_default();
            tokio::time::sleep(ends_in.saturating_sub(Duration::from_secs(2))).await;
            tracing::debug!(
                module = "sentry/ethereum/duties",
                current_epoch = epoch,
                next_epoch = epoch + 1,
                "Fetching beacon committees for next epoch"
            );
            let fetched = if announce {
                m.fetch_beacon_committee(epoch + 1, false).await
            } else {
                m.load_beacon_committee(epoch + 1).await
            };
            if let Err(e) = fetched {
                tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch required epoch duties in anticipation of an epoch change");
            }
            m.fetch_nice_to_have_epoch_duties().await;
        });
    }

    pub(crate) async fn on_chain_reorg(&self) {
        if !self.committees_enabled {
            return;
        }
        tracing::info!(
            module = "sentry/ethereum/duties",
            "Chain reorg detected - refetching beacon committees"
        );
        if let Err(e) = self.fetch_required_epoch_duties(true).await {
            tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch required epoch duties");
        }
    }

    async fn fetch_required_epoch_duties(&self, override_cache: bool) -> Result<()> {
        if !self.committees_enabled {
            return Ok(());
        }
        let w = self
            .wallclock()
            .ok_or_else(|| anyhow!("metadata service is not ready"))?;
        let epoch = w.current_epoch();
        if self.committees.get(&epoch).is_none() || override_cache {
            self.fetch_beacon_committee(epoch, false).await?;
        }
        Ok(())
    }

    async fn fetch_nice_to_have_epoch_duties(&self) {
        if !self.committees_enabled {
            return;
        }
        let Some(epoch) = self.wallclock().and_then(|w| w.current_epoch().checked_sub(1)) else {
            return;
        };
        if self.committees.get(&epoch).is_none()
            && let Err(e) = self.fetch_beacon_committee(epoch, false).await
        {
            tracing::debug!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch beacon committee for epoch {epoch}");
        }
    }

    pub(crate) async fn fetch_beacon_committee(
        &self,
        epoch: u64,
        check_cache: bool,
    ) -> Result<Arc<EpochCommittees>> {
        if !self.committees_enabled {
            bail!("beacon committees are not enabled");
        }
        if check_cache && let Some(c) = self.committees.get(&epoch) {
            return Ok(c);
        }
        let committees = self.load_beacon_committee(epoch).await?;
        let _ = self
            .duty_tx
            .send(DutyUpdate::Committees(epoch, committees.clone()));
        Ok(committees)
    }

    async fn load_beacon_committee(&self, epoch: u64) -> Result<Arc<EpochCommittees>> {
        let _guard = self.committee_lock.lock().await;
        tracing::debug!(
            module = "sentry/ethereum/duties",
            epoch,
            "Fetching beacon committee"
        );
        let rsp = self
            .client
            .get_beacon_states_committees(StateId::Head, None, None, Some(Epoch::new(epoch)))
            .await
            .map_err(|e| {
                tracing::error!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch beacon committees");
                anyhow!(e)
            })?
            .ok_or_else(|| anyhow!("beacon committees not found"))?;
        let committees = Arc::new(EpochCommittees::new(rsp.data));
        self.committees.insert(epoch, committees.clone());
        Ok(committees)
    }

    async fn fetch_current_proposer_duties(&self) {
        if !self.proposers_enabled {
            return;
        }
        let Some(w) = self.wallclock() else {
            return;
        };
        if let Err(e) = self.fetch_proposer_duties(w.current_epoch(), false).await {
            tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch proposer duties at startup, continuing without them");
        }
    }

    async fn fetch_proposer_duties(&self, epoch: u64, announce: bool) -> Result<()> {
        if self.proposers.get(&epoch).is_some() {
            return Ok(());
        }
        let _guard = self.proposer_lock.lock().await;
        tracing::debug!(
            module = "sentry/ethereum/duties",
            epoch,
            "Fetching proposer duties"
        );
        let rsp = self
            .client
            .get_validator_duties_proposer(Epoch::new(epoch))
            .await
            .map_err(|e| {
                tracing::error!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch proposer duties");
                anyhow!(e)
            })?;
        let duties = Arc::new(rsp.data);
        self.proposers.insert(epoch, duties.clone());
        if announce {
            let _ = self.duty_tx.send(DutyUpdate::Proposers(duties));
        }
        Ok(())
    }

    pub(crate) fn attestation_duties(&self, epoch: u64) -> Result<Arc<EpochCommittees>> {
        self.committees
            .get(&epoch)
            .ok_or_else(|| anyhow!("duties for epoch {epoch} are not known"))
    }

    pub(crate) fn proposer_duties(&self, epoch: u64) -> Result<Arc<Vec<ProposerData>>> {
        self.proposers
            .get(&epoch)
            .ok_or_else(|| anyhow!("duties for epoch {epoch} are not known"))
    }

    pub(crate) fn validator_index(&self, epoch: u64, slot: u64, index: u64, position: u64) -> Option<u64> {
        self.committees
            .get(&epoch)?
            .validator_index(slot, index, position)
    }

    pub(crate) async fn last_committee_index(&self, slot: u64) -> Result<u64> {
        let w = self
            .wallclock()
            .ok_or_else(|| anyhow!("wallclock is not available"))?;
        let epoch = w.epoch_of_slot(slot);
        let committees = self
            .fetch_beacon_committee(epoch, false)
            .await
            .map_err(|e| anyhow!("error fetching beacon committee for epoch {epoch}: {e}"))?;
        committees
            .list
            .iter()
            .filter(|c| c.slot.as_u64() == slot)
            .map(|c| c.index)
            .max()
            .ok_or_else(|| anyhow!("no committees found for slot {slot}"))
    }
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "a map_err adapter for eth2::Error, which is not std::error::Error"
)]
pub(crate) fn lh(e: eth2::Error) -> anyhow::Error {
    anyhow!("{e}")
}

const DUTY_RETRY_MAX: Duration = Duration::from_secs(10);

struct Backoff {
    next: Duration,
    max: Duration,
}

impl Backoff {
    fn new() -> Self {
        Self::up_to(Duration::from_secs(60))
    }

    fn up_to(max: Duration) -> Self {
        Self {
            next: Duration::from_millis(500),
            max,
        }
    }

    fn next(&mut self) -> Duration {
        let d = self.next;
        self.next = (self.next.mul_f64(1.5)).min(self.max);
        d
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use axum::{
        Json, Router,
        extract::{Path, Query},
        routing::get,
    };
    use serde_json::json;

    use super::*;

    const SLOTS_PER_EPOCH: u64 = 16;
    const SLOT_MS: u64 = 250;

    pub(crate) fn clock_after_genesis(since_genesis: Duration) -> (Clock, u64) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        let genesis_time = now.as_secs() - since_genesis.as_secs();
        let start = std::time::UNIX_EPOCH + Duration::from_secs(genesis_time) + since_genesis;
        (Clock::tokio_from(start), genesis_time)
    }

    pub(crate) async fn mock_beacon(genesis_time: u64) -> String {
        let enr = enr::Enr::builder()
            .build(&enr::k256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap())
            .unwrap()
            .to_base64();
        let committees = |Query(q): Query<HashMap<String, String>>| async move {
            let epoch: u64 = q["epoch"].parse().unwrap();
            let data: Vec<serde_json::Value> = (epoch * SLOTS_PER_EPOCH..(epoch + 1) * SLOTS_PER_EPOCH)
                .map(|slot| json!({"index": "0", "slot": slot.to_string(), "validators": [slot.to_string()]}))
                .collect();
            Json(json!({"execution_optimistic": false, "finalized": false, "data": data}))
        };
        let app = Router::new()
            .route(
                "/eth/v1/config/spec",
                get(|| async {
                    Json(json!({"data": {
                        "SLOT_DURATION_MS": SLOT_MS.to_string(),
                        "SLOTS_PER_EPOCH": SLOTS_PER_EPOCH.to_string(),
                        "DEPOSIT_CHAIN_ID": "1",
                        "FULU_FORK_EPOCH": "0"
                    }}))
                }),
            )
            .route(
                "/eth/v1/beacon/genesis",
                get(move || async move {
                    Json(json!({"data": {
                        "genesis_time": genesis_time.to_string(),
                        "genesis_validators_root": format!("0x{}", "11".repeat(32)),
                        "genesis_fork_version": "0x00000000"
                    }}))
                }),
            )
            .route(
                "/eth/v1/node/version",
                get(|| async { Json(json!({"data": {"version": "mock"}})) }),
            )
            .route(
                "/eth/v1/node/syncing",
                get(|| async {
                    Json(json!({"data": {
                        "is_syncing": false, "is_optimistic": false, "el_offline": false,
                        "head_slot": "1", "sync_distance": "0"
                    }}))
                }),
            )
            .route(
                "/eth/v1/node/identity",
                get(move || async move { Json(json!({"data": {"enr": enr}})) }),
            )
            .route("/eth/v1/beacon/states/head/committees", get(committees))
            .route(
                "/eth/v3/validator/blocks/{slot}",
                get(|| async {
                    let spec = types::ForkName::Fulu.make_genesis_spec(types::ChainSpec::mainnet());
                    let block = types::BeaconBlock::<Spec, types::BlindedPayload<Spec>>::empty(&spec);
                    (
                        [
                            ("Eth-Consensus-Version", "fulu"),
                            ("Eth-Execution-Payload-Blinded", "true"),
                            ("Eth-Execution-Payload-Value", "1"),
                            ("Eth-Consensus-Block-Value", "1"),
                        ],
                        Json(json!({"version": "fulu", "execution_payload_blinded": true, "execution_payload_value": "1", "consensus_block_value": "1", "data": block})),
                    )
                }),
            )
            .route(
                "/eth/v1/validator/duties/proposer/{epoch}",
                get(|Path(epoch): Path<u64>| async move {
                    let data: Vec<serde_json::Value> = (epoch * SLOTS_PER_EPOCH..(epoch + 1) * SLOTS_PER_EPOCH)
                        .map(|slot| json!({"pubkey": format!("0x{}", "aa".repeat(48)), "validator_index": slot.to_string(), "slot": slot.to_string()}))
                        .collect();
                    Json(json!({"dependent_root": format!("0x{}", "22".repeat(32)), "execution_optimistic": false, "data": data}))
                }),
            )
            .route(
                "/eth/v2/beacon/blocks/{block_id}",
                get(|| async {
                    let block = types::SignedBeaconBlock::<Spec>::from_block(
                        types::BeaconBlock::empty(&types::ChainSpec::mainnet()),
                        bls::Signature::empty(),
                    );
                    Json(json!({"version": "phase0", "execution_optimistic": false, "finalized": false, "data": block}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{addr}")
    }

    #[tokio::test(start_paused = true)]
    async fn next_epoch_committees_are_announced_once_after_startup() {
        let (clock, genesis_time) = clock_after_genesis(Duration::from_secs(1000));
        let config = EthereumConfig {
            beacon_node_address: mock_beacon(genesis_time).await,
            override_network_name: "mocknet".to_string(),
            ..Default::default()
        };
        let (beacon, mut duties) = BeaconNode::with_clock(&config, true, false, clock).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let w = beacon.wallclock().unwrap().clone();
        let next = w.current_epoch() + 1;
        let before_next_prefetch =
            w.epoch_start(next).duration_since(w.now()).unwrap_or_default() + Duration::from_millis(1500);
        tokio::time::sleep(before_next_prefetch).await;
        let mut announced = Vec::new();
        while let Ok(update) = duties.try_recv() {
            if let DutyUpdate::Committees(epoch, committees) = update {
                assert_eq!(committees.list.len() as u64, SLOTS_PER_EPOCH);
                announced.push(epoch);
            }
        }
        assert_eq!(
            announced.iter().filter(|e| **e == next).count(),
            1,
            "announced epochs {announced:?}"
        );
        assert!(beacon.attestation_duties(next).is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn an_epoch_reached_during_a_stall_still_fetches_its_duties() {
        let (clock, genesis_time) = clock_after_genesis(Duration::from_secs(1000));
        let config = EthereumConfig {
            beacon_node_address: mock_beacon(genesis_time).await,
            override_network_name: "mocknet".to_string(),
            ..Default::default()
        };
        let (beacon, mut duties) = BeaconNode::with_clock(&config, false, true, clock).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let w = beacon.wallclock().unwrap().clone();
        let until = |t: std::time::SystemTime| t.duration_since(w.now()).unwrap_or_default();
        let epoch = w.epoch_at(w.now() + Duration::from_secs(1)) + 1;

        tokio::time::sleep(until(w.epoch_start(epoch)).saturating_sub(Duration::from_millis(100))).await;
        tokio::time::advance(
            until(w.slot_start(epoch * SLOTS_PER_EPOCH + 1)) + Duration::from_millis(SLOT_MS / 2),
        )
        .await;
        let fetched = tokio::time::timeout(Duration::from_secs(2), async {
            while let Some(update) = duties.recv().await {
                if let DutyUpdate::Proposers(d) = update
                    && d.first()
                        .is_some_and(|d| w.epoch_of_slot(d.slot.as_u64()) == epoch)
                {
                    return true;
                }
            }
            false
        })
        .await;

        assert_eq!(
            fetched,
            Ok(true),
            "proposer duties of epoch {epoch}, first seen at its second slot"
        );
    }

    #[test]
    fn spec_parses_beacon_api_strings() {
        let raw: HashMap<String, serde_json::Value> = serde_json::from_str(
            r#"{"SECONDS_PER_SLOT":"12","SLOTS_PER_EPOCH":"32","DEPOSIT_CHAIN_ID":"1","GLOAS_FORK_EPOCH":"18446744073709551615","ELECTRA_FORK_EPOCH":"364032"}"#,
        )
        .unwrap();
        let s = ChainSpec::parse(&raw).unwrap();
        assert_eq!(s.seconds_per_slot, Duration::from_secs(12));
        assert_eq!(s.slots_per_epoch, 32);
        assert_eq!(s.deposit_chain_id, 1);
        assert_eq!(s.fork_epochs.get("electra"), Some(&364_032));
        assert!(!s.gloas_active_at(400_000).unwrap());
        assert_eq!(s.gloas_active_at(1).unwrap_err().to_string(), "no active fork");
    }
}
