use std::{
    collections::HashMap,
    str::FromStr,
    sync::{
        Arc, OnceLock, RwLock,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail};
use bls::PublicKeyBytes;
use eth2::{
    BeaconNodeHttpClient, Timeouts,
    types::{CommitteeData, GenesisData, ProposerData, StateId},
};
use sensitive_url::SensitiveUrl;
use serde::de::DeserializeOwned;
use sha2::Digest;
use tokio::sync::{Mutex, Notify, mpsc};
use types::Epoch;

use crate::{
    config::EthereumConfig,
    hexfmt::prefixed,
    networks::{self, NETWORK_NAME_NONE, Network},
    wallclock::Wallclock,
};
use xatu_common::duration;

pub(crate) type Spec = types::MainnetEthSpec;

const DUTIES_TTL: Duration = Duration::from_hours(1);

// Forks in order. `GENESIS` is not one of them, so phase0 only counts when a spec names
// `PHASE0_FORK_EPOCH`.
const FORK_ORDER: &[&str] = &[
    "phase0",
    "altair",
    "bellatrix",
    "capella",
    "deneb",
    "electra",
    "fulu",
    "gloas",
    "pq",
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

struct TtlMap<V>(RwLock<HashMap<u64, (Instant, Arc<V>)>>);

impl<V> TtlMap<V> {
    fn new() -> Self {
        Self(RwLock::new(HashMap::new()))
    }

    fn get(&self, k: u64) -> Option<Arc<V>> {
        let m = self.0.read().unwrap_or_else(std::sync::PoisonError::into_inner);
        m.get(&k)
            .filter(|(at, _)| at.elapsed() < DUTIES_TTL)
            .map(|(_, v)| v.clone())
    }

    fn set(&self, k: u64, v: Arc<V>) {
        let mut m = self.0.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        m.retain(|_, (at, _)| at.elapsed() < DUTIES_TTL);
        m.insert(k, (Instant::now(), v));
    }
}

pub(crate) struct BeaconNode {
    pub(crate) client: BeaconNodeHttpClient,
    pub(crate) http: reqwest::Client,
    base: String,
    override_network_name: String,
    meta: RwLock<Metadata>,
    wallclock: OnceLock<Arc<Wallclock>>,
    healthy: AtomicBool,
    successes: AtomicU32,
    failures: AtomicU32,
    syncing: RwLock<Option<bool>>,
    first_healthy: Notify,
    committees_enabled: bool,
    proposers_enabled: bool,
    committees_unsupported: AtomicBool,
    committees: TtlMap<EpochCommittees>,
    proposers: TtlMap<Vec<ProposerData>>,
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
                    network: Network::none(),
                    node_version: String::new(),
                    node_id_hash: String::new(),
                    identity: false,
                }),
                wallclock: OnceLock::new(),
                healthy: AtomicBool::new(false),
                successes: AtomicU32::new(0),
                failures: AtomicU32::new(0),
                syncing: RwLock::new(None),
                first_healthy: Notify::new(),
                committees_enabled,
                proposers_enabled,
                committees_unsupported: AtomicBool::new(false),
                committees: TtlMap::new(),
                proposers: TtlMap::new(),
                committee_lock: Mutex::new(()),
                proposer_lock: Mutex::new(()),
                last_sync_state: AtomicBool::new(false),
                duty_tx,
            }),
            duty_rx,
        ))
    }

    fn meta(&self) -> std::sync::RwLockReadGuard<'_, Metadata> {
        self.meta
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn meta_mut(&self) -> std::sync::RwLockWriteGuard<'_, Metadata> {
        self.meta
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        *self
            .syncing
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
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
        let mut network =
            networks::derive_from_genesis_root(&format!("{:?}", genesis.genesis_validators_root));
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
            let _ = self.wallclock.set(Arc::new(Wallclock::new(
                g.genesis_time,
                s.seconds_per_slot,
                s.slots_per_epoch,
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
        if !self.committees_enabled || self.committees_unsupported.load(Ordering::Relaxed) {
            return Ok(());
        }
        let epoch = self.wallclock().map_or(0, |w| w.current_epoch());
        if self.committees.get(epoch).is_none() {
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
                *self
                    .syncing
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(is_syncing);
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

    pub(crate) fn spawn_pollers(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(3));
            loop {
                t.tick().await;
                me.health_check().await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(Duration::from_secs(15));
            loop {
                t.tick().await;
                me.fetch_sync_status().await;
            }
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut t = tokio::time::interval(Duration::from_mins(15));
            loop {
                t.tick().await;
                if let Err(e) = me.fetch_node_version().await {
                    tracing::debug!(module = "consensus/beacon", error = %e, "Failed to fetch node version");
                }
            }
        });
        if let Some(w) = self.wallclock().cloned() {
            tokio::spawn(async move { w.run().await });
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
        tokio::spawn(async move {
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
                    if let Err(e) = self.fetch_required_epoch_duties(false).await
                        && !self.committees_unsupported.load(Ordering::Relaxed)
                    {
                        return Err(e);
                    }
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
        if self.committees_enabled {
            self.prefetch_next_epoch_committees(&w, w.current_epoch(), false);
        }
        let me = self.clone();
        tokio::spawn(async move {
            let mut rx = w.subscribe();
            loop {
                let slot = match rx.recv().await {
                    Ok(s) => s,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                };
                if slot % w.slots_per_epoch() != 0 {
                    continue;
                }
                let epoch = w.epoch_of_slot(slot);
                if me.committees_enabled {
                    let m = me.clone();
                    let wc = w.clone();
                    tokio::spawn(async move {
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
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        let mut backoff = Backoff::up_to(DUTY_RETRY_MAX);
                        loop {
                            if m.duties_ready().is_ok() {
                                match m.fetch_proposer_duties(epoch).await {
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
        tokio::spawn(async move {
            let ends_in = w
                .epoch_start(epoch + 1)
                .duration_since(std::time::SystemTime::now())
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
        if self.committees.get(epoch).is_none() || override_cache {
            self.fetch_beacon_committee(epoch, false).await?;
        }
        Ok(())
    }

    async fn fetch_nice_to_have_epoch_duties(&self) {
        if !self.committees_enabled {
            return;
        }
        let Some(w) = self.wallclock() else {
            return;
        };
        let epoch = w.current_epoch().wrapping_sub(1);
        if self.committees.get(epoch).is_none()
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
        if check_cache && let Some(c) = self.committees.get(epoch) {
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
            })?;
        // A beacon node without the committees endpoint (ethlambda) answers 404: the duties are ready without
        // committees, and unaggregated attestations go out without their validator index.
        let Some(rsp) = rsp else {
            if !self.committees_unsupported.swap(true, Ordering::Relaxed) {
                tracing::warn!(
                    module = "sentry/ethereum/duties",
                    error = "beacon committees not found",
                    "Beacon node does not serve beacon committees, continuing without them"
                );
            }
            bail!("beacon committees not found");
        };
        self.committees_unsupported.store(false, Ordering::Relaxed);
        let committees = Arc::new(EpochCommittees::new(rsp.data));
        self.committees.set(epoch, committees.clone());
        Ok(committees)
    }

    async fn fetch_current_proposer_duties(&self) {
        if !self.proposers_enabled {
            return;
        }
        let Some(w) = self.wallclock() else {
            return;
        };
        if let Err(e) = self.fetch_proposer_duties(w.current_epoch()).await {
            tracing::warn!(module = "sentry/ethereum/duties", error = %e, "Failed to fetch proposer duties at startup, continuing without them");
        }
    }

    async fn fetch_proposer_duties(&self, epoch: u64) -> Result<()> {
        if self.proposers.get(epoch).is_some() {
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
        self.proposers.set(epoch, duties.clone());
        let _ = self.duty_tx.send(DutyUpdate::Proposers(duties));
        Ok(())
    }

    pub(crate) fn attestation_duties(&self, epoch: u64) -> Result<Arc<EpochCommittees>> {
        self.committees
            .get(epoch)
            .ok_or_else(|| anyhow!("duties for epoch {epoch} are not known"))
    }

    pub(crate) fn proposer_duties(&self, epoch: u64) -> Result<Arc<Vec<ProposerData>>> {
        self.proposers
            .get(epoch)
            .ok_or_else(|| anyhow!("duties for epoch {epoch} are not known"))
    }

    pub(crate) fn validator_index(&self, epoch: u64, slot: u64, index: u64, position: u64) -> Option<u64> {
        self.committees.get(epoch)?.validator_index(slot, index, position)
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

/// A proposer's public key as the beacon node reports it. Lighthouse widens a 32-byte XMSS key to the BLS width
/// with 16 leading zero bytes, which a compressed BLS key never has (its first byte sets the compression flag).
pub(crate) fn duty_pubkey(key: &PublicKeyBytes) -> String {
    let bytes = key.serialize();
    prefixed(bytes.strip_prefix(&[0u8; 16][..]).unwrap_or(&bytes))
}

#[cfg(test)]
pub(crate) mod tests {
    use axum::{Json, Router, extract::Query, routing::get};
    use serde_json::json;

    use super::*;

    const SLOTS_PER_EPOCH: u64 = 16;
    const SLOT_MS: u64 = 250;

    pub(crate) async fn mock_beacon(genesis_time: u64) -> String {
        serve(mock_routes(genesis_time).route(
            "/eth/v1/beacon/states/head/committees",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let epoch: u64 = q["epoch"].parse().unwrap();
                let data: Vec<serde_json::Value> = (epoch * SLOTS_PER_EPOCH..(epoch + 1) * SLOTS_PER_EPOCH)
                    .map(|slot| json!({"index": "0", "slot": slot.to_string(), "validators": [slot.to_string()]}))
                    .collect();
                Json(json!({"execution_optimistic": false, "finalized": false, "data": data}))
            }),
        ))
        .await
    }

    async fn serve(app: Router) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("http://{addr}")
    }

    fn mock_routes(genesis_time: u64) -> Router {
        let enr = enr::Enr::builder()
            .build(&enr::k256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap())
            .unwrap()
            .to_base64();
        Router::new()
            .route(
                "/eth/v1/config/spec",
                get(|| async {
                    Json(json!({"data": {
                        "SLOT_DURATION_MS": SLOT_MS.to_string(),
                        "SLOTS_PER_EPOCH": SLOTS_PER_EPOCH.to_string(),
                        "DEPOSIT_CHAIN_ID": "1"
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
    }

    fn genesis_an_hour_ago() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 3600
    }

    async fn started(app: Router, committees: bool, proposers: bool) -> (Arc<BeaconNode>, bool) {
        let config = EthereumConfig {
            beacon_node_address: serve(app).await,
            override_network_name: "mocknet".to_string(),
            ..Default::default()
        };
        let (beacon, _duties) = BeaconNode::new(&config, committees, proposers).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        let ready = tokio::time::timeout(Duration::from_secs(3), beacon.start_services())
            .await
            .is_ok_and(|r| r.is_ok());
        (beacon, ready)
    }

    #[tokio::test]
    async fn duties_are_ready_when_the_node_has_no_committees_endpoint() {
        let (beacon, ready) = started(mock_routes(genesis_an_hour_ago()), true, false).await;
        assert!(ready, "duties did not become ready without a committees endpoint");
        assert!(beacon.synced().is_ok());

        let failing = mock_routes(genesis_an_hour_ago()).route(
            "/eth/v1/beacon/states/head/committees",
            get(|| async { axum::http::StatusCode::SERVICE_UNAVAILABLE }),
        );
        let (beacon, ready) = started(failing, true, false).await;
        assert!(!ready, "duties became ready while committees were failing");
        assert!(beacon.duties_ready().is_err());
    }

    #[tokio::test]
    async fn proposer_duties_keep_the_keys_the_node_reports() {
        let xmss = "0xFCF7A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C4C59";
        let bls = "0x93247f2209abcacf57b75a51dafae777f9dd38bc7053d1af526f220a7489a6d3a2753e5f3e8b1cfe39b56f43611df74a";
        let app = mock_routes(genesis_an_hour_ago()).route(
            "/eth/v1/validator/duties/proposer/{epoch}",
            get(move || async move {
                Json(json!({"dependent_root": format!("0x{}", "00".repeat(32)), "execution_optimistic": false, "data": [
                    {"pubkey": xmss, "validator_index": "7", "slot": "229"},
                    {"pubkey": bls, "validator_index": "9001", "slot": "230"},
                ]}))
            }),
        );
        let (beacon, ready) = started(app, false, true).await;
        assert!(ready);
        beacon.fetch_proposer_duties(7).await.unwrap();
        let duties: Vec<(u64, u64, String)> = beacon
            .proposer_duties(7)
            .unwrap()
            .iter()
            .map(|d| (d.slot.as_u64(), d.validator_index, duty_pubkey(&d.pubkey)))
            .collect();
        assert_eq!(
            duties,
            [(229, 7, xmss.to_lowercase()), (230, 9001, bls.to_string())]
        );
    }

    #[tokio::test]
    async fn next_epoch_committees_are_announced_once_after_startup() {
        let genesis_time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 1000;
        let config = EthereumConfig {
            beacon_node_address: mock_beacon(genesis_time).await,
            override_network_name: "mocknet".to_string(),
            ..Default::default()
        };
        let (beacon, mut duties) = BeaconNode::new(&config, true, false).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let w = beacon.wallclock().unwrap().clone();
        let next = w.current_epoch() + 1;
        let before_next_prefetch = w
            .epoch_start(next)
            .duration_since(std::time::SystemTime::now())
            .unwrap_or_default()
            + Duration::from_millis(1500);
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
