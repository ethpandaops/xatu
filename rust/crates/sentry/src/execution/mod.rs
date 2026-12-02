mod breaker;
mod client;
mod mempool;
mod metrics;
mod removals;
mod state_size;
mod tx;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Result, anyhow};
use serde_json::{Map, Value};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use xatu_proto::{
    Timestamp,
    pbjson_types::{UInt32Value, UInt64Value},
    xatu::{
        DecoratedEvent, Event, ExecutionStateSize, MempoolTransactionRemoved, Meta,
        client_meta::AdditionalData, decorated_event::Data, event::Name,
    },
};

use self::{
    client::{Client, StateSize},
    mempool::{MempoolWatcher, PendingTxRecord},
    metrics::Metrics,
    removals::RemovedTx,
    state_size::StateSizeWatcher,
};
use crate::{events::shift, hexfmt::prefixed, networks::NETWORK_NAME_UNKNOWN, sentry::Sentry};

const WATCHER_MEMPOOL: &str = "mempool";
const WATCHER_STATE_SIZE: &str = "state_size";
const INITIAL_BACKOFF: Duration = Duration::from_secs(5);
const MAX_BACKOFF: Duration = Duration::from_mins(5);
const HEALTH_INTERVAL: Duration = Duration::from_secs(15);
const REBUILD_AFTER: Duration = Duration::from_mins(2);
const EXECUTION_TTL: Duration = Duration::from_secs(30);
const STOPPED: &str = "execution watchers are stopped";

#[derive(Clone)]
enum Watcher {
    Mempool(Arc<MempoolWatcher>),
    StateSize(Arc<StateSizeWatcher>),
}

impl Watcher {
    fn healthy(&self) -> bool {
        match self {
            Self::Mempool(w) => w.healthy(),
            Self::StateSize(w) => w.healthy(),
        }
    }

    async fn stop(&self) {
        match self {
            Self::Mempool(w) => w.stop().await,
            Self::StateSize(w) => w.stop().await,
        }
    }
}

#[derive(Default)]
struct Shared {
    client: Option<Arc<Client>>,
    stops: Vec<Watcher>,
    stopped: bool,
}

#[derive(Default)]
pub(crate) struct Execution {
    shared: tokio::sync::Mutex<Shared>,
    state_size: Mutex<Option<Arc<StateSizeWatcher>>>,
    state_roots: Mutex<HashMap<String, (SystemTime, Instant)>>,
    cancel: CancellationToken,
    supervisor: Mutex<Option<JoinHandle<()>>>,
    shutting_down: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn start(sentry: &Arc<Sentry>) {
    let Some(config) = sentry.config.execution.as_ref().filter(|e| e.enabled) else {
        tracing::info!(module = "sentry", "Execution watchers disabled");
        return;
    };
    let mut network = sentry.beacon.network().name;
    if network.is_empty() {
        network = NETWORK_NAME_UNKNOWN.to_string();
    }
    let metrics = Metrics::new(&network);
    let mut specs = vec![WATCHER_MEMPOOL];
    if config.state_size_enabled() {
        specs.push(WATCHER_STATE_SIZE);
    } else {
        tracing::info!(module = "sentry", "Execution debug state size watcher disabled");
    }
    if sentry.execution.shutting_down.load(Ordering::Acquire) {
        tracing::info!(
            module = "sentry",
            "Shutdown already started, not starting execution watchers"
        );
        return;
    }
    for spec in &specs {
        sentry.set_execution_watcher_up(spec, false);
    }
    let me = sentry.clone();
    let handle = tokio::spawn(async move { supervise(&me, &specs, &metrics).await });
    *lock(&sentry.execution.supervisor) = Some(handle);
}

async fn supervise(s: &Arc<Sentry>, specs: &[&'static str], metrics: &Metrics) {
    let cancel = s.execution.cancel.clone();
    loop {
        let running = start_set(s, specs, metrics).await;
        if cancel.is_cancelled() {
            return;
        }
        if !watch_health(s, &running).await {
            return;
        }
        for spec in specs {
            s.set_execution_watcher_up(spec, false);
        }
        s.execution.stop_execution(false).await;
    }
}

async fn start_set(
    s: &Arc<Sentry>,
    specs: &[&'static str],
    metrics: &Metrics,
) -> Vec<(&'static str, Watcher)> {
    let starts = specs
        .iter()
        .map(|spec| async move { retry(s, spec, metrics).await.map(|w| (*spec, w)) });
    futures::future::join_all(starts)
        .await
        .into_iter()
        .flatten()
        .collect()
}

async fn retry(s: &Arc<Sentry>, name: &'static str, metrics: &Metrics) -> Option<Watcher> {
    let cancel = s.execution.cancel.clone();
    let mut backoff = INITIAL_BACKOFF;
    loop {
        let attempt = tokio::select! {
            () = cancel.cancelled() => return None,
            r = start_watcher(s, name, metrics) => r,
        };
        match attempt {
            Ok(w) => {
                s.set_execution_watcher_up(name, true);
                return Some(w);
            }
            Err(e) => {
                tracing::warn!(
                    module = "sentry",
                    error = %e,
                    watcher = name,
                    retry_in = backoff.as_nanos() as u64,
                    "Failed to start execution watcher, will retry"
                );
            }
        }
        tokio::select! {
            () = cancel.cancelled() => return None,
            () = tokio::time::sleep(backoff) => {}
        }
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

async fn start_watcher(s: &Arc<Sentry>, name: &'static str, metrics: &Metrics) -> Result<Watcher> {
    let client = s.execution.client(s).await?;
    let w = match name {
        WATCHER_MEMPOOL => start_mempool(s, client, metrics)?,
        _ => start_state_size(s, client),
    };
    {
        let mut shared = s.execution.shared.lock().await;
        if !shared.stopped {
            shared.stops.push(w.clone());
            drop(shared);
            if let Watcher::StateSize(ss) = &w {
                *lock(&s.execution.state_size) = Some(ss.clone());
            }
            return Ok(w);
        }
    }
    w.stop().await;
    Err(anyhow!(STOPPED))
}

async fn watch_health(s: &Arc<Sentry>, running: &[(&'static str, Watcher)]) -> bool {
    let cancel = s.execution.cancel.clone();
    let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + HEALTH_INTERVAL, HEALTH_INTERVAL);
    let mut unhealthy_since: HashMap<&str, Instant> = HashMap::new();
    loop {
        tokio::select! {
            () = cancel.cancelled() => return false,
            _ = ticker.tick() => {}
        }
        for (name, w) in running {
            if w.healthy() {
                s.set_execution_watcher_up(name, true);
                unhealthy_since.remove(name);
                continue;
            }
            s.set_execution_watcher_up(name, false);
            let Some(since) = unhealthy_since.get(name) else {
                unhealthy_since.insert(name, Instant::now());
                continue;
            };
            if since.elapsed() >= REBUILD_AFTER {
                let secs = since.elapsed().as_secs_f64().round();
                tracing::warn!(
                    module = "sentry",
                    watcher = *name,
                    unhealthy_for = Duration::from_secs_f64(secs).as_nanos() as u64,
                    "Execution watcher unhealthy, rebuilding the execution client and watchers"
                );
                return true;
            }
        }
    }
}

fn start_mempool(s: &Arc<Sentry>, client: Arc<Client>, metrics: &Metrics) -> Result<Watcher> {
    let Some(config) = s.config.execution.clone() else {
        return Err(anyhow!("execution config missing"));
    };
    let process = {
        let s = s.clone();
        let client = client.clone();
        Arc::new(move |record: PendingTxRecord, data: Arc<Value>| {
            let s = s.clone();
            let client = client.clone();
            Box::pin(async move { process_mempool_transaction(&s, &client, &record, &data).await })
                as futures::future::BoxFuture<'static, Result<()>>
        }) as mempool::ProcessCallback
    };
    let removed = if config.removed_txs_enabled && config.tx_pool_content_enabled {
        let s = s.clone();
        Some(Arc::new(move |removed: Vec<RemovedTx>| {
            let s = s.clone();
            Box::pin(async move { process_removed(&s, removed).await })
                as futures::future::BoxFuture<'static, ()>
        }) as mempool::RemovedCallback)
    } else {
        if config.removed_txs_enabled {
            tracing::warn!(
                module = "sentry",
                "removedTxsEnabled needs txPoolContentEnabled, not reporting removed transactions"
            );
        }
        None
    };
    let watcher = MempoolWatcher::new(
        client,
        Arc::new(config),
        metrics.clone(),
        process,
        removed,
        s.execution.cancel.child_token(),
    );
    watcher
        .start()
        .map_err(|e| anyhow!("failed to start mempool watcher: {e}"))?;
    Ok(Watcher::Mempool(watcher))
}

fn start_state_size(s: &Arc<Sentry>, client: Arc<Client>) -> Watcher {
    let config = s
        .config
        .execution
        .as_ref()
        .and_then(|e| e.state_size.clone())
        .unwrap_or_default();
    let callback = {
        let s = s.clone();
        let client = client.clone();
        Arc::new(move |data: StateSize| {
            let s = s.clone();
            let client = client.clone();
            Box::pin(async move { process_state_size(&s, &client, data).await })
                as futures::future::BoxFuture<'static, Result<()>>
        }) as state_size::StateSizeCallback
    };
    let trigger_mode = config.trigger_mode.clone();
    let watcher = StateSizeWatcher::new(client, config, callback, s.execution.cancel.child_token());
    watcher.start();
    tracing::info!(
        module = "sentry",
        trigger_mode = %trigger_mode,
        "Execution debug state size watcher started"
    );
    Watcher::StateSize(watcher)
}

impl Execution {
    async fn client(&self, s: &Arc<Sentry>) -> Result<Arc<Client>> {
        let mut shared = self.shared.lock().await;
        if shared.stopped {
            return Err(anyhow!(STOPPED));
        }
        if let Some(c) = &shared.client {
            return Ok(c.clone());
        }
        let config = s
            .config
            .execution
            .clone()
            .ok_or_else(|| anyhow!("execution config missing"))?;
        let client = Client::new(Arc::new(config), self.cancel.child_token())
            .await
            .map_err(|e| anyhow!("failed to create execution client: {e}"))?;
        if let Err(e) = client.start().await {
            client.stop().await;
            return Err(anyhow!("failed to start execution client: {e}"));
        }
        shared.client = Some(client.clone());
        Ok(client)
    }

    async fn stop_execution(&self, last: bool) {
        let mut shared = self.shared.lock().await;
        if last {
            shared.stopped = true;
        }
        lock(&self.state_size).take();
        while let Some(w) = shared.stops.pop() {
            w.stop().await;
        }
        if let Some(client) = shared.client.take() {
            client.stop().await;
        }
    }

    pub(crate) async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        self.cancel.cancel();
        let supervisor = lock(&self.supervisor).take();
        if let Some(handle) = supervisor {
            let _ = handle.await;
        }
        self.stop_execution(true).await;
    }

    pub(crate) async fn on_head_event(&self) -> Result<()> {
        let watcher = lock(&self.state_size).clone();
        match watcher {
            Some(w) => w.on_head_event().await,
            None => Ok(()),
        }
    }

    fn seen_state_root(&self, root: &str, now: SystemTime) -> Option<SystemTime> {
        let mut roots = lock(&self.state_roots);
        let at = Instant::now();
        roots.retain(|_, (_, expires)| *expires > at);
        if let Some((first, expires)) = roots.get_mut(root) {
            *expires = at + EXECUTION_TTL;
            return Some(*first);
        }
        roots.insert(root.to_string(), (now, at + EXECUTION_TTL));
        None
    }
}

fn event(name: Name, at: SystemTime, meta: xatu_proto::xatu::ClientMeta, data: Data) -> DecoratedEvent {
    DecoratedEvent {
        event: Some(Event {
            name: name as i32,
            date_time: Some(Timestamp::from(at)),
            id: uuid::Uuid::new_v4().to_string(),
        }),
        meta: Some(Meta {
            client: Some(meta),
            server: None,
        }),
        data: Some(data),
    }
}

async fn process_mempool_transaction(
    s: &Arc<Sentry>,
    client: &Client,
    record: &PendingTxRecord,
    data: &Value,
) -> Result<()> {
    let empty = Map::new();
    let fields = match data {
        Value::Object(m) => m,
        Value::Null => &empty,
        _ => {
            let e =
                anyhow!("json: cannot unmarshal non-object into Go value of type map[string]interface {{}}");
            tracing::error!(module = "sentry", error = %e, tx_hash = %record.hash, "Failed to unmarshal transaction data");
            return Err(e);
        }
    };
    let from = fields.get("from").and_then(Value::as_str).unwrap_or_default();
    let drift = s.drift_ms();
    let mut meta = s.client_meta(drift);
    let tx = match tx::parse_from_pool(fields, &record.hash) {
        Ok(tx) => tx,
        Err(e) => {
            tracing::error!(module = "sentry", error = %e, tx_hash = %record.hash, "Failed to parse transaction data");
            return Err(e);
        }
    };
    let (extra, recovery_error) = tx::additional_data(&tx, &record.hash, from, client.chain_id());
    if let Some(e) = recovery_error {
        tracing::error!(
            module = "sentry",
            event = "MEMPOOL_TRANSACTION_V2",
            error = %e,
            "Failed to get transaction sender through signature recovery"
        );
    }
    meta.additional_data = Some(AdditionalData::MempoolTransactionV2(extra));
    let ev = event(
        Name::MempoolTransactionV2,
        shift(record.first_seen, drift),
        meta,
        Data::MempoolTransactionV2(prefixed(&tx::raw(&tx))),
    );
    if let Err(e) = s.handle(ev).await {
        tracing::error!(module = "sentry", error = %e, tx_hash = %record.hash, "Failed to handle decorated event");
        return Err(e);
    }
    s.add_event_stream_events("mempool_transaction", 1);
    Ok(())
}

async fn process_removed(s: &Arc<Sentry>, removed: Vec<RemovedTx>) {
    for r in removed {
        let drift = s.drift_ms();
        let meta = s.client_meta(drift);
        let tx = &r.tx;
        let mut data = MempoolTransactionRemoved {
            hash: tx.hash.clone(),
            from: tx.from.to_checksum(None),
            to: tx.to.map_or_default(|a| prefixed(a.as_slice())),
            nonce: Some(UInt64Value { value: tx.nonce }),
            r#type: Some(UInt32Value {
                value: u32::from(tx.ty),
            }),
            gas: Some(UInt64Value { value: tx.gas }),
            gas_tip_cap: tx.gas_tip_cap.to_string(),
            gas_fee_cap: tx.gas_fee_cap.to_string(),
            blob_gas_fee_cap: tx.blob_gas_fee_cap.map_or_default(|v| v.to_string()),
            reason: r.reason.to_string(),
            first_seen: Some(Timestamp::from(shift(tx.first_seen, drift))),
            last_seen: Some(Timestamp::from(shift(tx.last_seen, drift))),
            pool: tx.pool.to_string(),
            account_nonce: r.account_nonce.map(|value| UInt64Value { value }),
            ..Default::default()
        };
        if let Some(replacement) = &r.replacement {
            data.replacement_hash.clone_from(&replacement.hash);
            data.replacement_gas_tip_cap = replacement.gas_tip_cap.to_string();
            data.replacement_gas_fee_cap = replacement.gas_fee_cap.to_string();
        }
        let ev = event(
            Name::MempoolTransactionRemoved,
            shift(r.detected_at, drift),
            meta,
            Data::MempoolTransactionRemoved(data),
        );
        if let Err(e) = s.handle(ev).await {
            tracing::error!(module = "sentry", error = %e, tx_hash = %tx.hash, "Failed to handle decorated event");
            continue;
        }
        s.add_event_stream_events("mempool_transaction_removed", 1);
    }
}

async fn process_state_size(s: &Arc<Sentry>, client: &Client, data: StateSize) -> Result<()> {
    let drift = s.drift_ms();
    let now = shift(SystemTime::now(), drift);
    let exec = client.metadata();
    if !exec.initialized {
        tracing::debug!(
            module = "sentry",
            "Skipping state size event - execution client metadata not yet initialized"
        );
        return Ok(());
    }
    let mut meta = s.client_meta(drift);
    if let Some(e) = meta.ethereum.as_mut().and_then(|e| e.execution.as_mut()) {
        e.implementation = exec.implementation;
        e.version = exec.version;
        e.version_major = exec.version_major;
        e.version_minor = exec.version_minor;
        e.version_patch = exec.version_patch;
    }
    if let Some(first) = s.execution.seen_state_root(&data.state_root, now) {
        tracing::debug!(
            module = "sentry",
            event = "EXECUTION_STATE_SIZE",
            state_root = %data.state_root,
            block_number = %data.block_number,
            time_since_first_seen = SystemTime::now().duration_since(first).unwrap_or_default().as_nanos() as u64,
            "Ignoring duplicate state size event"
        );
        return Ok(());
    }
    let state_root = data.state_root.clone();
    let block_number = data.block_number.clone();
    let ev = event(
        Name::ExecutionStateSize,
        now,
        meta,
        Data::ExecutionStateSize(ExecutionStateSize {
            account_bytes: data.account_bytes,
            account_trienode_bytes: data.account_trienode_bytes,
            account_trienodes: data.account_trienodes,
            accounts: data.accounts,
            block_number: data.block_number,
            contract_code_bytes: data.contract_code_bytes,
            contract_codes: data.contract_codes,
            state_root: data.state_root,
            storage_bytes: data.storage_bytes,
            storage_trienode_bytes: data.storage_trienode_bytes,
            storage_trienodes: data.storage_trienodes,
            storages: data.storages,
        }),
    );
    if let Err(e) = s.handle(ev).await {
        tracing::error!(
            module = "sentry",
            error = %e,
            state_root = %state_root,
            block_number = %block_number,
            "Failed to handle decorated state size event"
        );
        return Err(e);
    }
    s.add_event_stream_events("execution_state_size", 1);
    tracing::debug!(
        module = "sentry",
        state_root = %state_root,
        block_number = %block_number,
        "Processed execution debug state size event"
    );
    Ok(())
}
