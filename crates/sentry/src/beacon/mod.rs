mod duties;
#[cfg(test)]
pub(crate) mod tests;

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
    BeaconNodeHttpClient,
    types::{GenesisData, ProposerData},
};
use parking_lot::RwLock;
use serde::de::DeserializeOwned;
use sha2::Digest;
use tokio::sync::{Mutex, Notify, mpsc};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use crate::config::EthereumConfig;
use xatu_common::duration;
use xatu_ethereum::{
    beacon::{self as eth_beacon, ChainConfig, error, spec_u64},
    wallclock::{Clock, Wallclock},
};

use self::duties::{Duties, duties};
pub(crate) use self::duties::{DutyUpdate, EpochCommittees};

pub(crate) type Spec = types::MainnetEthSpec;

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
        let config = ChainConfig::from_spec(raw)?;
        let fork_epochs = raw
            .keys()
            .filter_map(|k| {
                let name = k.strip_suffix("_FORK_EPOCH")?;
                Some((name.to_lowercase(), spec_u64(raw, k)?))
            })
            .collect();
        Ok(Self {
            seconds_per_slot: config.slot_duration,
            slots_per_epoch: config.slots_per_epoch,
            deposit_chain_id: config.deposit_chain_id,
            fork_epochs,
        })
    }

    pub(crate) fn fork_at(&self, epoch: u64) -> Result<&'static str> {
        FORK_ORDER
            .iter()
            .rev()
            .find(|f| self.fork_epochs.get(**f).is_some_and(|e| *e <= epoch))
            .copied()
            .ok_or_else(|| anyhow!("no active fork"))
    }

    pub(crate) fn gloas_active_at(&self, epoch: u64) -> Result<bool> {
        let current = self.fork_at(epoch)?;
        Ok(FORK_ORDER.iter().position(|f| *f == current) >= FORK_ORDER.iter().position(|f| *f == "gloas"))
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

/// A proposer's public key as the beacon node reports it. Lighthouse widens a 32-byte XMSS key to the BLS width
/// with 16 leading zero bytes, which a compressed BLS key never has (its first byte sets the compression flag).
pub(crate) fn duty_pubkey(key: &bls::PublicKeyBytes) -> String {
    let bytes = key.serialize();
    xatu_common::bytes::hex0x(bytes.strip_prefix(&[0u8; 16][..]).unwrap_or(&bytes))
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
    committees_unsupported: AtomicBool,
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
        let http = reqwest::Client::builder()
            .default_headers(eth_beacon::headers(&config.beacon_node_headers)?)
            .build()
            .context("building beacon node http client")?;
        let url = eth_beacon::parse_address(&config.beacon_node_address)?;
        let client = eth_beacon::client(url, http.clone(), Duration::from_secs(600));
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
                committees_unsupported: AtomicBool::new(false),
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
            .map_err(error)?;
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
            .map_err(error)?;
        let spec = ChainSpec::parse(&raw.data)?;
        self.meta_mut().spec = Some(spec);
        Ok(())
    }

    async fn fetch_genesis(&self) -> Result<()> {
        let g = self.client.get_beacon_genesis().await.map_err(error)?.data;
        self.meta_mut().genesis = Some(g);
        Ok(())
    }

    pub(crate) async fn fetch_node_version(&self) -> Result<()> {
        let v = self.client.get_node_version().await.map_err(error)?.data.version;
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
        let (id, name) =
            eth_beacon::known_network(genesis.genesis_validators_root).unwrap_or((0, NETWORK_NAME_UNKNOWN));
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
        self.tasks
            .spawn(xatu_common::logging::in_task_context(async move {
                tokio::select! {
                    () = stopping.cancelled() => {}
                    () = fut => {}
                }
            }));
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
}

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
