mod decode;
mod e2store;
mod listing;

use std::{
    collections::{HashMap, HashSet},
    fmt,
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use futures::{
    FutureExt, StreamExt,
    future::{BoxFuture, Shared},
};
use moka::{future::Cache, policy::EvictionPolicy};
use prometheus::{CounterVec, HistogramVec};
use tokio::{sync::Semaphore, time::timeout_at};
use types::{ChainSpec, Hash256};
use xatu_common::metrics;

use self::{
    decode::{check_links, decode_blocks, decode_envelopes},
    e2store::{
        FileIndex, TYPE_COMPRESSED_ENVELOPE, TYPE_COMPRESSED_SIGNED_BEACON_BLOCK, era_tail_size,
        indexed_entries, parse_envelope_tail, parse_era_tail, plan_window, slot_index_size,
    },
    listing::{EraFile, Listing, next_page},
};
use crate::{
    beacon::{SharedBlock, SharedEnvelope},
    config::BlockArchiveConfig,
};

const MODULE: &str = "cannon/ethereum/blockarchive";
const LISTING_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LISTING_SIZE: usize = 64 << 20;
const MAX_LISTING_PAGES: usize = 1000;
const INDEX_CACHE_SIZE: u64 = 16;
const WINDOW_MEMO_SIZE: u64 = 64;
const SKIPPED_CACHE_SIZE: u64 = 1024;
const BEACON_RETRY_AFTER: Duration = Duration::from_secs(10);
const MAINNET_SLOTS_PER_ERA: u64 = 8192;
const MODE_ERA: &str = "era";
const MODE_RANGE: &str = "range";
const RESULT_HIT: &str = "hit";
const RESULT_UNCOVERED: &str = "not_covered";
const RESULT_NOT_CANONICAL: &str = "not_canonical";
const RESULT_NO_BEACON: &str = "beacon_missing";
const RESULT_BEACON_ERROR: &str = "beacon_error";
const RESULT_UNAVAILABLE: &str = "unavailable";
const RESULT_ERROR: &str = "error";
const SKIPPED_FILE: &str = "file";

#[derive(Clone)]
pub(crate) struct Slot {
    pub(crate) block: SharedBlock,
    pub(crate) envelope: SharedEnvelope,
    pub(crate) envelope_known: bool,
}

pub(crate) type Slots = HashMap<u64, Slot>;

pub(crate) struct Chain {
    pub(crate) spec: Arc<ChainSpec>,
    pub(crate) slots_per_epoch: u64,
    pub(crate) slots_per_era: u64,
}

impl Chain {
    /// The era whose file holds `slot`'s block: era N holds slots `[(N-1)*slots_per_era, N*slots_per_era)`.
    const fn era_of(&self, slot: u64) -> u64 {
        slot / self.slots_per_era + 1
    }

    const fn era_start(&self, era: u64) -> u64 {
        (era - 1) * self.slots_per_era
    }

    fn has_envelopes_at(&self, slot: u64) -> bool {
        self.spec
            .fork_name_at_epoch(types::Epoch::new(slot / self.slots_per_epoch))
            .gloas_enabled()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct BlockId {
    pub(crate) root: Hash256,
    pub(crate) signature: Vec<u8>,
}

pub(crate) type CanonicalBlock =
    Box<dyn Fn(u64) -> BoxFuture<'static, Result<Option<BlockId>>> + Send + Sync>;

#[derive(Clone, Debug)]
enum FetchError {
    Corrupt(String),
    Missing(String),
    Unreachable(String),
    NotCanonical(String),
    Beacon(String),
    BeaconMissing(u64),
    Other(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt(e) => write!(f, "corrupt archive file: {e}"),
            Self::Missing(e) => write!(f, "archive file not found: {e}"),
            Self::Unreachable(e) => write!(f, "archive unreachable: {e}"),
            Self::NotCanonical(e) => write!(f, "era window is not the beacon node's canonical chain: {e}"),
            Self::Beacon(e) => write!(f, "beacon node lookup failed: {e}"),
            Self::BeaconMissing(slot) => write!(f, "beacon node has no block at slot {slot}"),
            Self::Other(e) => f.write_str(e),
        }
    }
}

impl FetchError {
    fn context(self, prefix: &str) -> Self {
        let wrap = |e: String| format!("{prefix}: {e}");
        match self {
            Self::Corrupt(e) => Self::Corrupt(wrap(e)),
            Self::Missing(e) => Self::Missing(wrap(e)),
            Self::Unreachable(e) => Self::Unreachable(wrap(e)),
            Self::NotCanonical(e) => Self::NotCanonical(wrap(e)),
            Self::Beacon(e) => Self::Beacon(wrap(e)),
            Self::Other(e) => Self::Other(wrap(e)),
            missing @ Self::BeaconMissing(_) => missing,
        }
    }
}

struct Metrics {
    lookups: CounterVec,
    fetches: CounterVec,
    fetch_duration: HistogramVec,
    fetched_bytes: CounterVec,
    blocks: CounterVec,
    envelopes: CounterVec,
}

impl Metrics {
    fn new() -> Self {
        let ns = "xatu_cannon_ethereum_block_archive";
        Self {
            lookups: metrics::counter_vec(
                &format!("{ns}_lookups_total"),
                "Era archive lookups for a slot by result (hit, not_covered, not_canonical, beacon_missing, beacon_error, unavailable, error)",
                &["network", "result"],
            ),
            fetches: metrics::counter_vec(
                &format!("{ns}_fetches_total"),
                "Era fetches by mode (era, range) and result (ok, error)",
                &["network", "mode", "result"],
            ),
            fetch_duration: metrics::histogram_vec(
                &format!("{ns}_fetch_duration_seconds"),
                "Time to download and decode a whole era or an era range",
                vec![0.05, 0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0, 60.0, 120.0],
                &["network", "mode"],
            ),
            fetched_bytes: metrics::counter_vec(
                &format!("{ns}_fetched_bytes_total"),
                "Bytes downloaded from the archive",
                &["network"],
            ),
            blocks: metrics::counter_vec(
                &format!("{ns}_blocks_decoded_total"),
                "Beacon blocks decoded from era files",
                &["network"],
            ),
            envelopes: metrics::counter_vec(
                &format!("{ns}_envelopes_decoded_total"),
                "Execution payload envelopes decoded from era envelope sidecars",
                &["network"],
            ),
        }
    }

    fn lookup(&self, network: &str, result: &str) {
        self.lookups.with_label_values(&[network, result]).inc();
    }

    fn fetched(&self, network: &str, mode: &str, elapsed: Duration, size: u64, slots: Option<&Slots>) {
        let (mut blocks, mut envelopes) = (0u64, 0u64);
        for s in slots.into_iter().flat_map(HashMap::values) {
            blocks += u64::from(s.block.is_some());
            envelopes += u64::from(s.envelope.is_some());
        }
        let result = if slots.is_some() { "ok" } else { "error" };
        self.fetches.with_label_values(&[network, mode, result]).inc();
        self.fetch_duration
            .with_label_values(&[network, mode])
            .observe(elapsed.as_secs_f64());
        self.fetched_bytes
            .with_label_values(&[network])
            .inc_by(size as f64);
        self.blocks.with_label_values(&[network]).inc_by(blocks as f64);
        self.envelopes
            .with_label_values(&[network])
            .inc_by(envelopes as f64);
    }
}

struct Expiring<V: Clone + Send + Sync + 'static> {
    cache: Cache<String, (V, Instant)>,
    ttl: Duration,
}

impl<V: Clone + Send + Sync + 'static> Expiring<V> {
    fn new(capacity: u64, ttl: Duration) -> Self {
        Self {
            cache: Cache::builder()
                .max_capacity(capacity)
                .eviction_policy(EvictionPolicy::lru())
                .build(),
            ttl,
        }
    }

    async fn get(&self, key: &str) -> Option<V> {
        let (v, expires) = self.cache.get(key).await?;
        if Instant::now() < expires {
            return Some(v);
        }
        self.cache.invalidate(key).await;
        None
    }

    async fn insert(&self, key: String, v: V, ttl: Option<Duration>) {
        let expires = Instant::now() + ttl.unwrap_or(self.ttl);
        self.cache.insert(key, (v, expires)).await;
    }
}

struct Group<T: Clone + Send + Sync + 'static> {
    inflight: Mutex<HashMap<String, Shared<BoxFuture<'static, T>>>>,
}

impl<T: Clone + Send + Sync + 'static> Group<T> {
    fn new() -> Self {
        Self {
            inflight: Mutex::new(HashMap::new()),
        }
    }

    fn run<F>(
        self: &Arc<Self>,
        key: &str,
        failed: T,
        make: impl FnOnce() -> F,
    ) -> Shared<BoxFuture<'static, T>>
    where
        F: Future<Output = T> + Send + 'static,
    {
        let mut inflight = self
            .inflight
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(running) = inflight.get(key) {
            return running.clone();
        }
        let group = Arc::clone(self);
        let owned = key.to_string();
        let flight = make();
        let task = tokio::spawn(xatu_common::logging::in_task_context(async move {
            let out = flight.await;
            group
                .inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&owned);
            out
        }));
        let shared = async move { task.await.unwrap_or(failed) }.boxed().shared();
        inflight.insert(key.to_string(), shared.clone());
        shared
    }
}

struct WindowMemo {
    blocks: HashSet<u64>,
    envelopes: HashSet<u64>,
}

#[derive(Default)]
struct State {
    chain: Option<Arc<Chain>>,
    eras: HashMap<u64, EraFile>,
    listed: Option<Instant>,
    unavailable: Option<Instant>,
}

type FetchResult = std::result::Result<Arc<Slots>, FetchError>;

pub(crate) struct Archive {
    cfg: BlockArchiveConfig,
    client: reqwest::Client,
    base: String,
    listing_url: String,
    canonical: CanonicalBlock,
    metrics: Metrics,
    sem: Arc<Semaphore>,
    state: Mutex<State>,
    fetches: Arc<Group<FetchResult>>,
    listings: Arc<Group<std::result::Result<(), String>>>,
    skipped: Expiring<&'static str>,
    indexes: Cache<String, Arc<FileIndex>>,
    windows: Expiring<Arc<WindowMemo>>,
}

pub(crate) const fn max_fetch_slots(cfg: &BlockArchiveConfig) -> u64 {
    if cfg.range_slots == 0 {
        MAINNET_SLOTS_PER_ERA
    } else {
        cfg.range_slots
    }
}

impl Archive {
    pub(crate) fn new(cfg: &BlockArchiveConfig, canonical: CanonicalBlock) -> Result<Arc<Self>> {
        let base = cfg.url.trim_end_matches('/').to_string();
        let listing_url = if cfg.listing_url.is_empty() {
            format!("{base}/")
        } else {
            cfg.listing_url.clone()
        };
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::USER_AGENT,
            reqwest::header::HeaderValue::from_static("xatu-cannon"),
        );
        for (k, v) in &cfg.headers {
            headers.insert(
                reqwest::header::HeaderName::from_bytes(k.as_bytes())?,
                reqwest::header::HeaderValue::from_str(v)?,
            );
        }
        Ok(Arc::new(Self {
            cfg: cfg.clone(),
            client: reqwest::Client::builder().default_headers(headers).build()?,
            base,
            listing_url,
            canonical,
            metrics: Metrics::new(),
            sem: Arc::new(Semaphore::new(
                usize::try_from(cfg.max_concurrent_fetches).unwrap_or(1).max(1),
            )),
            state: Mutex::new(State::default()),
            fetches: Arc::new(Group::new()),
            listings: Arc::new(Group::new()),
            skipped: Expiring::new(SKIPPED_CACHE_SIZE, cfg.listing_ttl),
            indexes: Cache::builder()
                .max_capacity(INDEX_CACHE_SIZE)
                .eviction_policy(EvictionPolicy::lru())
                .build(),
            windows: Expiring::new(WINDOW_MEMO_SIZE, cfg.listing_ttl),
        }))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) async fn slots(
        self: &Arc<Self>,
        network: &str,
        chain: impl FnOnce() -> Result<Chain>,
        slot: u64,
    ) -> Result<Option<Arc<Slots>>> {
        let (chain, file) = match self.resolve(network, chain, slot).await {
            Err(e) => {
                self.metrics.lookup(network, RESULT_ERROR);
                return Err(e);
            }
            Ok(None) => {
                self.metrics.lookup(network, RESULT_UNAVAILABLE);
                return Ok(None);
            }
            Ok(Some((_, None))) => {
                self.metrics.lookup(network, RESULT_UNCOVERED);
                return Ok(None);
            }
            Ok(Some((chain, Some(file)))) => (chain, file),
        };
        let era = chain.era_of(slot);
        let (first, last) = self.window(&chain, era, slot);
        let key = window_key(&file.name, first, last);
        if let Some(result) = self.skipped.get(&key).await {
            self.metrics.lookup(network, result);
            return Ok(None);
        }
        if let Some(memo) = self.windows.get(&key).await
            && !memo.blocks.contains(&slot)
        {
            self.metrics.lookup(network, RESULT_UNCOVERED);
            return Ok(None);
        }
        let failed = Err(FetchError::Other("era fetch task failed".into()));
        let fetch = self.fetches.run(&key, failed, || {
            let (me, network, file, key) = (Arc::clone(self), network.to_string(), file.clone(), key.clone());
            async move { me.fetch(&network, &chain, era, &file, &key, first, last).await }
        });
        match fetch.await {
            Ok(slots) => {
                let result = if slots.contains_key(&slot) {
                    RESULT_HIT
                } else {
                    RESULT_UNCOVERED
                };
                self.metrics.lookup(network, result);
                Ok(Some(slots))
            }
            Err(e) => self.failed(network, &file, key, e).await,
        }
    }

    async fn failed(
        &self,
        network: &str,
        file: &EraFile,
        key: String,
        err: FetchError,
    ) -> Result<Option<Arc<Slots>>> {
        match err {
            FetchError::BeaconMissing(slot) => {
                self.skipped.insert(key.clone(), RESULT_NO_BEACON, None).await;
                self.metrics.lookup(network, RESULT_NO_BEACON);
                tracing::warn!(
                    module = MODULE,
                    window = %key,
                    slot,
                    "Beacon node has no block at the era window's anchor slot, serving the window from the beacon node"
                );
                return Ok(None);
            }
            FetchError::NotCanonical(_) => {
                self.skipped.insert(key.clone(), RESULT_NOT_CANONICAL, None).await;
                self.metrics.lookup(network, RESULT_NOT_CANONICAL);
                tracing::warn!(
                    module = MODULE,
                    error = %err,
                    window = %key,
                    "Era window disagrees with the beacon node, serving it from the beacon node"
                );
                return Ok(None);
            }
            FetchError::Beacon(_) => {
                self.skipped
                    .insert(key, RESULT_BEACON_ERROR, Some(BEACON_RETRY_AFTER))
                    .await;
                self.metrics.lookup(network, RESULT_BEACON_ERROR);
                return Err(anyhow::anyhow!("{err}"));
            }
            FetchError::Corrupt(_) | FetchError::Missing(_) => self.skip(&file.name).await,
            FetchError::Unreachable(_) => self.mark_unavailable(),
            FetchError::Other(_) => {}
        }
        self.metrics.lookup(network, RESULT_ERROR);
        Err(anyhow::anyhow!("{err}"))
    }

    pub(crate) async fn has_envelopes(
        self: &Arc<Self>,
        network: &str,
        chain: impl FnOnce() -> Result<Chain>,
        slot: u64,
    ) -> Result<bool> {
        let Some((chain, Some(file))) = self.resolve(network, chain, slot).await? else {
            return Ok(false);
        };
        if file.envelopes.is_none() || !chain.has_envelopes_at(slot) {
            return Ok(false);
        }
        let (first, last) = self.window(&chain, chain.era_of(slot), slot);
        let key = window_key(&file.name, first, last);
        if self.skipped.get(&key).await.is_some() {
            return Ok(false);
        }
        if let Some(memo) = self.windows.get(&key).await {
            return Ok(memo.envelopes.contains(&slot));
        }
        Ok(true)
    }

    async fn resolve(
        self: &Arc<Self>,
        network: &str,
        chain: impl FnOnce() -> Result<Chain>,
        slot: u64,
    ) -> Result<Option<(Arc<Chain>, Option<EraFile>)>> {
        if self.is_unavailable() {
            return Ok(None);
        }
        let chain = self.chain_config(chain)?;
        match self.lookup(network, chain.era_of(slot)).await {
            Ok(file) => Ok(Some((chain, file))),
            Err(e) => {
                self.mark_unavailable();
                Err(e)
            }
        }
    }

    fn chain_config(&self, chain: impl FnOnce() -> Result<Chain>) -> Result<Arc<Chain>> {
        if let Some(chain) = &self.state().chain {
            return Ok(Arc::clone(chain));
        }
        let chain = chain().map_err(|e| anyhow::anyhow!("failed to resolve chain configuration: {e:#}"))?;
        if chain.slots_per_epoch == 0 || chain.slots_per_era == 0 {
            anyhow::bail!("incomplete chain configuration");
        }
        let chain = Arc::new(chain);
        self.state().chain = Some(Arc::clone(&chain));
        Ok(chain)
    }

    fn window(&self, chain: &Chain, era: u64, slot: u64) -> (u64, u64) {
        let start = chain.era_start(era);
        let end = start + chain.slots_per_era - 1;
        let range = self.cfg.range_slots;
        if range == 0 {
            return (start, end);
        }
        let first = start + (slot - start) / range * range;
        if end - first < range {
            return (first, end);
        }
        (first, first + range - 1)
    }

    fn mark_unavailable(&self) {
        self.state().unavailable = Some(Instant::now() + self.cfg.listing_ttl);
    }

    fn is_unavailable(&self) -> bool {
        self.state()
            .unavailable
            .is_some_and(|until| Instant::now() < until)
    }

    async fn skip(&self, name: &str) {
        self.skipped.insert(name.to_string(), SKIPPED_FILE, None).await;
        self.indexes.invalidate(name).await;
    }

    async fn lookup(self: &Arc<Self>, network: &str, era: u64) -> Result<Option<EraFile>> {
        let fresh = self
            .state()
            .listed
            .is_some_and(|at| at.elapsed() < self.cfg.listing_ttl);
        if !fresh {
            let refresh = self
                .listings
                .run("listing", Err("listing task failed".into()), || {
                    let (me, network) = (Arc::clone(self), network.to_string());
                    async move {
                        match tokio::time::timeout(LISTING_TIMEOUT, me.refresh(&network)).await {
                            Ok(r) => r,
                            Err(_) => Err("era listing: deadline exceeded".to_string()),
                        }
                    }
                });
            refresh.await.map_err(|e| anyhow::anyhow!(e))?;
        }
        let Some(mut file) = self.state().eras.get(&era).cloned() else {
            return Ok(None);
        };
        if self.skipped.get(&file.name).await.is_some() {
            return Ok(None);
        }
        if let Some(envelopes) = &file.envelopes
            && self.skipped.get(envelopes).await.is_some()
        {
            file.envelopes = None;
        }
        Ok(Some(file))
    }

    async fn refresh(&self, network: &str) -> std::result::Result<(), String> {
        let mut found = Listing::new(network).map_err(|e| e.to_string())?;
        let mut target = Some(self.listing_url.clone());
        let mut pages = 0;
        while let Some(page) = target {
            if pages == MAX_LISTING_PAGES {
                return Err(format!("era listing: more than {MAX_LISTING_PAGES} pages"));
            }
            let body = self
                .listing_page(&page)
                .await
                .map_err(|e| format!("era listing: {e}"))?;
            pages += 1;
            found.add(&body);
            target = next_page(&page, &body).map_err(|e| format!("era listing: {e}"))?;
        }
        let eras = found.files();
        let count = eras.len();
        {
            let mut state = self.state();
            state.eras = eras;
            state.listed = Some(Instant::now());
        }
        if count == 0 {
            tracing::warn!(
                module = MODULE,
                network,
                eras = count,
                pages,
                "Era listing names no era files for the network"
            );
        } else {
            tracing::debug!(
                module = MODULE,
                network,
                eras = count,
                pages,
                "Refreshed era listing"
            );
        }
        Ok(())
    }

    async fn listing_page(&self, target: &str) -> std::result::Result<Vec<u8>, String> {
        let rsp = self.get(target, None).await.map_err(|e| e.to_string())?;
        let origin = xatu_common::redact::origin(target);
        if rsp.status() != reqwest::StatusCode::OK {
            return Err(format!(
                "unexpected status {} from {origin}",
                rsp.status().as_u16()
            ));
        }
        let mut body = Vec::new();
        let mut stream = rsp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("failed to read {origin}: {e}"))?;
            body.extend_from_slice(&chunk);
            if body.len() > MAX_LISTING_SIZE {
                return Err(format!("{origin} is larger than {MAX_LISTING_SIZE} bytes"));
            }
        }
        Ok(body)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the window is named by its era, file and slots"
    )]
    async fn fetch(
        self: Arc<Self>,
        network: &str,
        chain: &Chain,
        era: u64,
        file: &EraFile,
        key: &str,
        first: u64,
        last: u64,
    ) -> FetchResult {
        let wait = Instant::now() + self.cfg.timeout;
        let Ok(Ok(_permit)) = timeout_at(wait.into(), Arc::clone(&self.sem).acquire_owned()).await else {
            return Err(FetchError::Other(
                "waiting to fetch from the archive: context deadline exceeded".into(),
            ));
        };
        let deadline = Instant::now() + self.cfg.timeout;
        let slots = self
            .load(network, chain, era, file, first, last, deadline)
            .await?;
        let memo = WindowMemo {
            blocks: slots.keys().copied().collect(),
            envelopes: slots
                .iter()
                .filter(|(_, s)| s.envelope_known)
                .map(|(slot, _)| *slot)
                .collect(),
        };
        self.windows.insert(key.to_string(), Arc::new(memo), None).await;
        Ok(Arc::new(slots))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the window is named by its era, file and slots"
    )]
    async fn load(
        &self,
        network: &str,
        chain: &Chain,
        era: u64,
        file: &EraFile,
        first: u64,
        last: u64,
        deadline: Instant,
    ) -> std::result::Result<Slots, FetchError> {
        let start = Instant::now();
        let era_start = chain.era_start(era);
        let mode = if first == era_start && last == era_start + chain.slots_per_era - 1 {
            MODE_ERA
        } else {
            MODE_RANGE
        };
        let (slots, size) = self.load_range(chain, era, file, first, last, deadline).await;
        self.metrics
            .fetched(network, mode, start.elapsed(), size, slots.as_ref().ok());
        let slots = slots.map_err(|e| e.context(&format!("era {era} slots {first}..{last}")))?;
        tracing::debug!(
            module = MODULE,
            slots = %format!("{first}..{last}"),
            proven = slots.len(),
            mode,
            bytes = size,
            duration = %xatu_common::duration::format(start.elapsed()),
            "Loaded blocks from era archive"
        );
        Ok(slots)
    }

    async fn load_range(
        &self,
        chain: &Chain,
        era: u64,
        file: &EraFile,
        first: u64,
        last: u64,
        deadline: Instant,
    ) -> (std::result::Result<Slots, FetchError>, u64) {
        let spe = chain.slots_per_era;
        let idx = match self
            .index(&file.name, era_tail_size(spe), deadline, move |tail, size| {
                parse_era_tail(tail, size, era, spe)
            })
            .await
        {
            Ok(idx) => idx,
            Err(e) => return (Err(e), 0),
        };
        let Some(plan) = plan_window(&idx.slots, first, last) else {
            return (Ok(Slots::new()), 0);
        };
        let want = match timeout_at(deadline.into(), (self.canonical)(plan.anchor)).await {
            Ok(Ok(Some(id))) => id,
            Ok(Ok(None)) => return (Err(FetchError::BeaconMissing(plan.anchor)), 0),
            Ok(Err(e)) => {
                return (
                    Err(FetchError::Beacon(format!(
                        "block at slot {}: {e:#}",
                        plan.anchor
                    ))),
                    0,
                );
            }
            Err(_) => {
                return (
                    Err(FetchError::Beacon(format!(
                        "block at slot {}: context deadline exceeded",
                        plan.anchor
                    ))),
                    0,
                );
            }
        };
        let (raw, mut size) = match self
            .entries(
                &file.name,
                &idx,
                TYPE_COMPRESSED_SIGNED_BEACON_BLOCK,
                plan.read_first,
                plan.read_last,
                deadline,
            )
            .await
        {
            (Ok(raw), size) => (raw, size),
            (Err(e), size) => return (Err(e), size),
        };
        let spec = Arc::clone(&chain.spec);
        let decoded =
            tokio::task::spawn_blocking(xatu_common::logging::in_task_context_blocking(move || {
                let decoded = decode_blocks(&spec, &raw)?;
                check_links(&decoded)?;
                Ok::<_, anyhow::Error>(decoded)
            }))
            .await;
        let decoded = match decoded {
            Ok(Ok(decoded)) => decoded,
            Ok(Err(e)) => return (Err(FetchError::Corrupt(format!("{}: {e:#}", file.name))), size),
            Err(e) => {
                return (
                    Err(FetchError::Other(format!("era decode task failed: {e}"))),
                    size,
                );
            }
        };
        let Some(got) = decoded.get(&plan.anchor) else {
            return (
                Err(FetchError::Corrupt(format!(
                    "{}: no block at indexed slot {}",
                    file.name, plan.anchor
                ))),
                size,
            );
        };
        let got_sig = got.block.signature().serialize().to_vec();
        if got.root != want.root || got_sig != want.signature {
            return (
                Err(FetchError::NotCanonical(format!(
                    "{} has block {:?} signed {} at slot {}, the beacon node {:?} signed {}",
                    file.name,
                    got.root,
                    crate::util::hex0x(&got_sig),
                    plan.anchor,
                    want.root,
                    crate::util::hex0x(&want.signature)
                ))),
                size,
            );
        }
        let mut blocks = HashMap::new();
        let mut slots = Slots::with_capacity((plan.hi - plan.lo + 1) as usize);
        for s in plan.lo..=plan.hi {
            let block = decoded.get(&s).cloned();
            if let Some(b) = &block {
                blocks.insert(s, Arc::clone(b));
            }
            slots.insert(
                s,
                Slot {
                    block,
                    envelope: None,
                    envelope_known: false,
                },
            );
        }
        let Some(sidecar) = file.envelopes.as_deref() else {
            return (Ok(slots), size);
        };
        if !chain.has_envelopes_at(plan.hi) {
            return (Ok(slots), size);
        }
        let next = if plan.succ {
            decoded.get(&plan.read_last).cloned()
        } else {
            None
        };
        let (envelopes, n) = self
            .load_envelopes(sidecar, era, spe, &blocks, next, first, last, deadline)
            .await;
        size += n;
        match envelopes {
            Ok(envelopes) => {
                for (s, envelope) in envelopes {
                    slots.insert(
                        s,
                        Slot {
                            block: blocks.get(&s).cloned(),
                            envelope,
                            envelope_known: true,
                        },
                    );
                }
            }
            Err(e) => {
                self.skip(sidecar).await;
                tracing::warn!(
                    module = MODULE,
                    error = %e,
                    file = sidecar,
                    "Skipping envelope sidecar, envelopes come from the beacon node"
                );
            }
        }
        (Ok(slots), size)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the window is named by its era, file and slots"
    )]
    async fn load_envelopes(
        &self,
        name: &str,
        era: u64,
        slots_per_era: u64,
        blocks: &HashMap<u64, Arc<crate::beacon::Block>>,
        next: Option<Arc<crate::beacon::Block>>,
        first: u64,
        last: u64,
        deadline: Instant,
    ) -> (std::result::Result<HashMap<u64, SharedEnvelope>, FetchError>, u64) {
        let idx = match self
            .index(
                name,
                slot_index_size(slots_per_era),
                deadline,
                move |tail, size| parse_envelope_tail(tail, size, era, slots_per_era),
            )
            .await
        {
            Ok(idx) => idx,
            Err(e) => return (Err(e), 0),
        };
        let (raw, size) = match self
            .entries(name, &idx, TYPE_COMPRESSED_ENVELOPE, first, last, deadline)
            .await
        {
            (Ok(raw), size) => (raw, size),
            (Err(e), size) => return (Err(e), size),
        };
        let blocks = blocks.clone();
        let decoded =
            tokio::task::spawn_blocking(xatu_common::logging::in_task_context_blocking(move || {
                decode_envelopes(&blocks, &raw, next.as_ref())
            }))
            .await;
        match decoded {
            Ok(Ok(envelopes)) => (Ok(envelopes), size),
            Ok(Err(e)) => (Err(FetchError::Corrupt(format!("{name}: {e:#}"))), size),
            Err(e) => (
                Err(FetchError::Other(format!("envelope decode task failed: {e}"))),
                size,
            ),
        }
    }

    async fn entries(
        &self,
        name: &str,
        idx: &FileIndex,
        typ: u16,
        first: u64,
        last: u64,
        deadline: Instant,
    ) -> (std::result::Result<HashMap<u64, Vec<u8>>, FetchError>, u64) {
        let Some((lo, hi)) = idx.slots.span(first, last, idx.end) else {
            return (Ok(HashMap::new()), 0);
        };
        let buf = match self.get_range(&self.file_url(name), lo, hi - 1, deadline).await {
            Ok(buf) => buf,
            Err(e) => return (Err(e), 0),
        };
        let size = buf.len() as u64;
        let raw = indexed_entries(&idx.slots, typ, first, last, &buf, lo)
            .map_err(|e| FetchError::Corrupt(format!("{name}: {e:#}")));
        (raw, size)
    }

    async fn index(
        &self,
        name: &str,
        tail_size: u64,
        deadline: Instant,
        parse: impl FnOnce(&[u8], u64) -> Result<FileIndex> + Send,
    ) -> std::result::Result<Arc<FileIndex>, FetchError> {
        self.indexes
            .try_get_with(name.to_string(), async {
                let (tail, size) = self.get_tail(&self.file_url(name), tail_size, deadline).await?;
                parse(&tail, size)
                    .map(Arc::new)
                    .map_err(|e| FetchError::Corrupt(format!("{name}: {e:#}")))
            })
            .await
            .map_err(|e| (*e).clone())
    }

    fn file_url(&self, name: &str) -> String {
        format!("{}/{name}", self.base)
    }

    async fn get(
        &self,
        target: &str,
        range: Option<String>,
    ) -> std::result::Result<reqwest::Response, FetchError> {
        let mut req = self.client.get(target);
        if let Some(range) = range {
            req = req.header(reqwest::header::RANGE, range);
        }
        req.send()
            .await
            .map_err(|e| FetchError::Unreachable(e.without_url().to_string()))
    }

    async fn get_tail(
        &self,
        target: &str,
        n: u64,
        deadline: Instant,
    ) -> std::result::Result<(Vec<u8>, u64), FetchError> {
        let read = async {
            let rsp = self.get(target, Some(format!("bytes=-{n}"))).await?;
            match rsp.status() {
                reqwest::StatusCode::PARTIAL_CONTENT => {
                    let header = content_range(&rsp);
                    let parsed = parse_content_range(&header);
                    let Some((first, last, size)) = parsed.filter(|(_, last, size)| *last + 1 == *size)
                    else {
                        return Err(FetchError::Unreachable(format!(
                            "unexpected Content-Range {header:?} for the last {n} bytes"
                        )));
                    };
                    if last - first + 1 != n {
                        return Err(FetchError::Corrupt(format!(
                            "file of {size} bytes is shorter than its {n} byte index"
                        )));
                    }
                    let tail = read_body(rsp, 0, n)
                        .await
                        .map_err(|e| FetchError::Unreachable(format!("failed to read file tail: {e}")))?;
                    Ok((tail, size))
                }
                reqwest::StatusCode::OK => {
                    let size = rsp.content_length().unwrap_or(0);
                    if size < n {
                        return Err(FetchError::Corrupt(format!(
                            "file of {size} bytes is shorter than its {n} byte index"
                        )));
                    }
                    let tail = read_body(rsp, size - n, n)
                        .await
                        .map_err(|e| FetchError::Unreachable(format!("failed to read file tail: {e}")))?;
                    Ok((tail, size))
                }
                status => Err(status_error(status, target)),
            }
        };
        timeout_at(deadline.into(), read)
            .await
            .unwrap_or_else(|_| Err(FetchError::Unreachable("context deadline exceeded".into())))
    }

    async fn get_range(
        &self,
        target: &str,
        first: u64,
        last: u64,
        deadline: Instant,
    ) -> std::result::Result<Vec<u8>, FetchError> {
        let read = async {
            let rsp = self.get(target, Some(format!("bytes={first}-{last}"))).await?;
            let skip = match rsp.status() {
                reqwest::StatusCode::PARTIAL_CONTENT => {
                    let header = content_range(&rsp);
                    if !header.starts_with(&format!("bytes {first}-{last}/")) {
                        return Err(FetchError::Unreachable(format!(
                            "unexpected Content-Range {header:?} for bytes {first}-{last}"
                        )));
                    }
                    0
                }
                reqwest::StatusCode::OK => first,
                status => return Err(status_error(status, target)),
            };
            read_body(rsp, skip, last - first + 1)
                .await
                .map_err(|e| FetchError::Unreachable(format!("failed to read range: {e}")))
        };
        timeout_at(deadline.into(), read)
            .await
            .unwrap_or_else(|_| Err(FetchError::Unreachable("context deadline exceeded".into())))
    }
}

fn window_key(name: &str, first: u64, last: u64) -> String {
    format!("{name}/{first}-{last}")
}

fn content_range(rsp: &reqwest::Response) -> String {
    rsp.headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

fn parse_content_range(header: &str) -> Option<(u64, u64, u64)> {
    let (range, size) = header.strip_prefix("bytes ")?.split_once('/')?;
    let (first, last) = range.split_once('-')?;
    Some((first.parse().ok()?, last.parse().ok()?, size.parse().ok()?))
}

fn status_error(status: reqwest::StatusCode, target: &str) -> FetchError {
    let name = target.rsplit_once('/').map_or("", |(_, name)| name);
    let file = format!("{}/{name}", xatu_common::redact::origin(target));
    if matches!(status, reqwest::StatusCode::NOT_FOUND | reqwest::StatusCode::GONE) {
        return FetchError::Missing(file);
    }
    FetchError::Unreachable(format!("unexpected status {} for {file}", status.as_u16()))
}

async fn read_body(rsp: reqwest::Response, mut skip: u64, len: u64) -> std::result::Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    let mut stream = rsp.bytes_stream();
    while (out.len() as u64) < len {
        let Some(chunk) = stream.next().await else {
            return Err("unexpected EOF".into());
        };
        let chunk = chunk.map_err(|e| e.to_string())?;
        let mut data = chunk.as_ref();
        if skip > 0 {
            let n = skip.min(data.len() as u64);
            skip -= n;
            data = &data[n as usize..];
        }
        let want = (len - out.len() as u64).min(data.len() as u64) as usize;
        out.extend_from_slice(&data[..want]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::{
        fmt::Write as _,
        io::Write,
        sync::atomic::{AtomicUsize, Ordering},
    };

    use axum::{
        Router,
        extract::{Path, State as AxumState},
        http::{HeaderMap, StatusCode, header},
        response::{IntoResponse, Response},
        routing::get,
    };
    use bls::Signature;
    use ssz::Encode;
    use types::{
        BeaconBlock, ExecutionBlockHash, ExecutionPayloadEnvelope, ForkName, SignedBeaconBlock,
        SignedExecutionPayloadEnvelope,
    };

    use super::*;
    use crate::beacon::{E, block_root};

    const SLOTS_PER_ERA: u64 = 64;

    struct TestBlock {
        slot: u64,
        root: Hash256,
        ssz: Vec<u8>,
        envelope: Option<Vec<u8>>,
    }

    #[tokio::test]
    async fn a_flight_nobody_awaited_is_not_reused() {
        let group = Arc::new(Group::new());
        let (done, finished) = tokio::sync::oneshot::channel();
        drop(group.run("era", 0, || async move {
            let _ = done.send(());
            1
        }));
        finished.await.unwrap();

        let next = group.run("era", 0, || async { 2 });

        assert_eq!(next.await, 2);
        assert!(group.inflight.lock().unwrap().is_empty());
    }

    fn signature(slot: u64) -> Signature {
        let mut bytes = [0u8; 96];
        bytes[0] = 0xc0;
        bytes[1..9].copy_from_slice(&slot.to_le_bytes());
        Signature::deserialize(&bytes).unwrap()
    }

    fn payload_hash(slot: u64) -> ExecutionBlockHash {
        ExecutionBlockHash::from_root(Hash256::left_padding_from(&(0xee00 + slot).to_be_bytes()))
    }

    /// A chain of blocks at `slots` of `spec`'s genesis fork; from Gloas, the payloads of `withheld`
    /// slots are withheld and the others applied.
    fn chain(spec: &ChainSpec, slots: &[u64], withheld: &[u64]) -> Vec<TestBlock> {
        let mut parent = Hash256::repeat_byte(1);
        let mut head = ExecutionBlockHash::from_root(Hash256::repeat_byte(0xaa));
        slots
            .iter()
            .map(|&slot| {
                let mut message = BeaconBlock::<E>::empty(spec);
                *message.slot_mut() = types::Slot::new(slot);
                *message.parent_root_mut() = parent;
                let applied = !withheld.contains(&slot);
                if let Ok(body) = message.body_gloas_mut() {
                    let bid = &mut body.signed_execution_payload_bid.message;
                    bid.parent_block_hash = head;
                    bid.block_hash = payload_hash(slot);
                    if applied {
                        head = payload_hash(slot);
                    }
                }
                let mut block = SignedBeaconBlock::from_block(message, signature(slot));
                let gloas = block.fork_name_unchecked().gloas_enabled();
                let root = block_root(&mut block);
                parent = root;
                let envelope = (gloas && applied).then(|| {
                    let mut message = ExecutionPayloadEnvelope::<E>::empty();
                    message.payload.block_hash = payload_hash(slot);
                    message.beacon_block_root = root;
                    SignedExecutionPayloadEnvelope {
                        message,
                        signature: Signature::empty(),
                    }
                    .as_ssz_bytes()
                });
                TestBlock {
                    slot,
                    root,
                    ssz: block.as_ssz_bytes(),
                    envelope,
                }
            })
            .collect()
    }

    fn snappy(data: &[u8]) -> Vec<u8> {
        let mut w = snap::write::FrameEncoder::new(Vec::new());
        w.write_all(data).unwrap();
        w.into_inner().unwrap()
    }

    fn entry(typ: u16, data: &[u8]) -> Vec<u8> {
        let mut out = typ.to_le_bytes().to_vec();
        out.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(data);
        out
    }

    fn slot_index(start: u64, offsets: &[i64]) -> Vec<u8> {
        let mut data = start.to_le_bytes().to_vec();
        for o in offsets {
            data.extend_from_slice(&o.to_le_bytes());
        }
        data.extend_from_slice(&(offsets.len() as u64).to_le_bytes());
        entry(0x3269, &data)
    }

    /// An e2store file of `entries` by slot of era 1, followed by its slot index and, for an era file,
    /// a state entry and its index.
    fn e2s(entries: &[(u64, u16, Vec<u8>)], era_file: bool) -> Vec<u8> {
        let mut file = entry(0x3265, &[]);
        let mut positions = HashMap::new();
        for (slot, typ, data) in entries {
            positions.insert(*slot, file.len() as i64);
            file.extend(entry(*typ, &snappy(data)));
        }
        let state = file.len() as i64;
        if era_file {
            file.extend(entry(0x0002, &snappy(b"state")));
        }
        let index = file.len() as i64;
        let offsets: Vec<i64> = (0..SLOTS_PER_ERA)
            .map(|s| positions.get(&s).map_or(0, |p| p - index))
            .collect();
        file.extend(slot_index(0, &offsets));
        if era_file {
            let state_index = file.len() as i64;
            file.extend(slot_index(SLOTS_PER_ERA, &[state - state_index]));
        }
        file
    }

    struct Server {
        url: String,
        requests: Arc<AtomicUsize>,
    }

    async fn serve(files: HashMap<String, Vec<u8>>) -> Server {
        type Files = Arc<HashMap<String, Vec<u8>>>;
        async fn listing(AxumState((files, requests)): AxumState<(Files, Arc<AtomicUsize>)>) -> String {
            requests.fetch_add(1, Ordering::Relaxed);
            files.keys().fold(String::new(), |mut out, f| {
                let _ = write!(out, r#"<a href="{f}">{f}</a>"#);
                out
            })
        }
        async fn file(
            AxumState((files, requests)): AxumState<(Files, Arc<AtomicUsize>)>,
            Path(name): Path<String>,
            headers: HeaderMap,
        ) -> Response {
            requests.fetch_add(1, Ordering::Relaxed);
            let Some(data) = files.get(&name) else {
                return StatusCode::NOT_FOUND.into_response();
            };
            let len = data.len();
            let range = headers
                .get(header::RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|r| r.strip_prefix("bytes="))
                .unwrap_or_default();
            let (first, last) = match range.split_once('-') {
                Some(("", n)) => (len - n.parse::<usize>().unwrap(), len - 1),
                Some((a, b)) => (a.parse().unwrap(), b.parse::<usize>().unwrap()),
                None => return data.clone().into_response(),
            };
            (
                StatusCode::PARTIAL_CONTENT,
                [(header::CONTENT_RANGE, format!("bytes {first}-{last}/{len}"))],
                data[first..=last].to_vec(),
            )
                .into_response()
        }
        let requests = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route("/", get(listing))
            .route("/{name}", get(file))
            .with_state((Arc::new(files), Arc::clone(&requests)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        Server { url, requests }
    }

    fn archive(url: &str, blocks: &[TestBlock], forged: Option<u64>) -> Arc<Archive> {
        let ids: HashMap<u64, BlockId> = blocks
            .iter()
            .map(|b| {
                let root = if forged == Some(b.slot) {
                    Hash256::repeat_byte(0xff)
                } else {
                    b.root
                };
                let signature = signature(b.slot).serialize().to_vec();
                (b.slot, BlockId { root, signature })
            })
            .collect();
        let cfg = BlockArchiveConfig {
            enabled: true,
            url: url.to_string(),
            range_slots: 16,
            ..BlockArchiveConfig::default()
        };
        Archive::new(
            &cfg,
            Box::new(move |slot| {
                let id = ids.get(&slot).cloned();
                Box::pin(async move { Ok(id) })
            }),
        )
        .unwrap()
    }

    fn test_chain(spec: &ChainSpec) -> Chain {
        Chain {
            spec: Arc::new(spec.clone()),
            slots_per_epoch: 32,
            slots_per_era: SLOTS_PER_ERA,
        }
    }

    fn lookups(archive: &Archive, network: &str, result: &str) -> f64 {
        archive
            .metrics
            .lookups
            .with_label_values(&[network, result])
            .get()
    }

    fn era_files(network: &str, blocks: &[TestBlock]) -> HashMap<String, Vec<u8>> {
        let entries: Vec<_> = blocks
            .iter()
            .map(|b| (b.slot, TYPE_COMPRESSED_SIGNED_BEACON_BLOCK, b.ssz.clone()))
            .collect();
        HashMap::from([(format!("{network}-00001-0123abcd.era"), e2s(&entries, true))])
    }

    async fn reply(raw: &'static [u8]) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0u8; 4096]).await;
                let _ = stream.write_all(raw).await;
            }
        });
        port
    }

    #[tokio::test]
    async fn fetch_errors_leave_out_the_archive_credentials() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = closed.local_addr().unwrap().port();
        drop(closed);
        let ports = [
            refused,
            reply(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").await,
            reply(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n").await,
            reply(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n<a").await,
        ];
        for port in ports {
            let base = format!("http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET");
            let cfg = BlockArchiveConfig {
                enabled: true,
                url: base.clone(),
                listing_url: format!("{base}/?token=QUERYSECRET"),
                ..BlockArchiveConfig::default()
            };
            let archive = Archive::new(&cfg, Box::new(|_| Box::pin(async { Ok(None) }))).unwrap();
            let listing = archive.refresh("net").await.unwrap_err();
            let deadline = Instant::now() + Duration::from_secs(5);
            let tail = archive
                .get_tail(&archive.file_url("net-00001-0123abcd.era"), 8, deadline)
                .await
                .unwrap_err()
                .to_string();
            for err in [listing, tail] {
                for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
                    assert!(!err.contains(secret), "{secret} in {err}");
                }
            }
        }
    }

    #[tokio::test]
    async fn serves_proven_window_with_missed_slots() {
        let spec = ChainSpec::mainnet();
        let slots: Vec<u64> = (1..SLOTS_PER_ERA).filter(|s| ![5, 20].contains(s)).collect();
        let blocks = chain(&spec, &slots, &[]);
        let server = serve(era_files("proven", &blocks)).await;
        let archive = archive(&server.url, &blocks, None);

        let window = archive
            .slots("proven", || Ok(test_chain(&spec)), 7)
            .await
            .unwrap()
            .unwrap();
        let mut proven: Vec<u64> = window.keys().copied().collect();
        proven.sort_unstable();
        assert_eq!(proven, (1..=15).collect::<Vec<_>>());
        assert_eq!(window[&7].block.as_ref().unwrap().root, blocks[5].root);
        assert!(window[&5].block.is_none());
        assert_eq!(lookups(&archive, "proven", RESULT_HIT), 1.0);

        let requests = server.requests.load(Ordering::Relaxed);
        let outside = archive
            .slots("proven", || Ok(test_chain(&spec)), 0)
            .await
            .unwrap();
        assert!(outside.is_none());
        assert_eq!(lookups(&archive, "proven", RESULT_UNCOVERED), 1.0);
        assert_eq!(server.requests.load(Ordering::Relaxed), requests);

        let later = archive
            .slots("proven", || Ok(test_chain(&spec)), 20)
            .await
            .unwrap()
            .unwrap();
        assert!(later[&20].block.is_none());
        assert_eq!(
            later[&21].block.as_ref().unwrap().block.parent_root(),
            blocks[17].root
        );
        assert_eq!(lookups(&archive, "proven", RESULT_HIT), 2.0);
    }

    #[tokio::test]
    async fn skips_window_the_beacon_node_disagrees_with() {
        let spec = ChainSpec::mainnet();
        let slots: Vec<u64> = (0..SLOTS_PER_ERA).collect();
        let blocks = chain(&spec, &slots, &[]);
        let server = serve(era_files("forked", &blocks)).await;
        let archive = archive(&server.url, &blocks, Some(16));

        assert!(
            archive
                .slots("forked", || Ok(test_chain(&spec)), 3)
                .await
                .unwrap()
                .is_none()
        );
        let requests = server.requests.load(Ordering::Relaxed);
        assert!(
            archive
                .slots("forked", || Ok(test_chain(&spec)), 4)
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(server.requests.load(Ordering::Relaxed), requests);
        assert_eq!(lookups(&archive, "forked", RESULT_NOT_CANONICAL), 2.0);
        assert!(
            archive
                .slots("forked", || Ok(test_chain(&spec)), 40)
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn proves_gloas_envelopes_and_withheld_payloads_from_sidecar() {
        let spec = ForkName::Gloas.make_genesis_spec(ChainSpec::mainnet());
        let slots: Vec<u64> = (0..SLOTS_PER_ERA).filter(|s| *s != 9).collect();
        let blocks = chain(&spec, &slots, &[3, 15]);
        let mut files = era_files("gloas", &blocks);
        let envelopes: Vec<_> = blocks
            .iter()
            .filter_map(|b| Some((b.slot, TYPE_COMPRESSED_ENVELOPE, b.envelope.clone()?)))
            .collect();
        files.insert(
            "gloas-00001-0123abcd.envelopes.e2s".into(),
            e2s(&envelopes, false),
        );
        let server = serve(files).await;
        let archive = archive(&server.url, &blocks, None);
        let chain_of = || Ok(test_chain(&spec));

        assert!(archive.has_envelopes("gloas", chain_of, 2).await.unwrap());
        let window = archive.slots("gloas", chain_of, 2).await.unwrap().unwrap();
        let applied = &window[&2];
        assert!(applied.envelope_known);
        let envelope = applied.envelope.as_ref().unwrap();
        assert_eq!(envelope.message.beacon_block_root, blocks[2].root);
        assert!(window[&3].envelope_known && window[&3].envelope.is_none());
        assert!(window[&15].envelope_known && window[&15].envelope.is_none());
        assert!(!window[&9].envelope_known && window[&9].block.is_none());
        assert!(!archive.has_envelopes("gloas", chain_of, 9).await.unwrap());
    }
}
