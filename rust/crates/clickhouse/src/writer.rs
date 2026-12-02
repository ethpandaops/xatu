use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use clickhouse::Client;
use clickhouse::native::Block;
use serde::Deserialize;
use tokio::sync::{Semaphore, SemaphorePermit, watch};
use xatu_proto::xatu::DecoratedEvent;

use crate::config::{ChGoConfig, ClickHouseConfig, TableConfig, setting_value};
use crate::limiter::AdaptiveLimiter;
use crate::route::{FlattenError, Route};
use crate::router::event_name_str;
use crate::telemetry::{LogSampler, Metrics};
use crate::{TableWriteError, WriteError, dsn, tls};

pub type TableEvents = HashMap<&'static str, Vec<Arc<DecoratedEvent>>>;

const HTTP_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
pub struct FlushResult {
    pub invalid_events: Vec<Arc<DecoratedEvent>>,
    pub table_errors: BTreeMap<String, TableWriteError>,
}

impl FlushResult {
    pub fn is_ok(&self) -> bool {
        self.table_errors.is_empty()
    }

    pub fn error_message(&self) -> Option<String> {
        if self.table_errors.is_empty() {
            return None;
        }
        Some(
            self.table_errors
                .values()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
    }

    pub fn is_permanent(&self) -> bool {
        !self.table_errors.is_empty() && self.table_errors.values().all(TableWriteError::is_permanent)
    }

    pub fn any_transient(&self) -> bool {
        self.table_errors.values().any(|e| !e.is_permanent())
    }
}

pub struct Writer {
    cfg: ClickHouseConfig,
    chgo: ChGoConfig,
    metrics: Arc<Metrics>,
    client: Client,
    database: String,
    routes: HashMap<&'static str, Arc<dyn Route>>,
    tables: RwLock<HashMap<String, Arc<TableWriter>>>,
    pool: Pool,
    stop: watch::Sender<bool>,
    stopped: AtomicBool,
    metrics_task: Mutex<Option<tokio::task::JoinHandle<()>>>,
    abandoned: Arc<Abandoned>,
}

const COMPONENT: &str = "chgo_writer";

// Statistics follow puddle's for the `chgo_pool_*` metrics: a connection counts as created when an acquire
// finds none idle, and idle connections drop back to `minConns` after `connMaxIdleTime` without use.
struct Pool {
    conns: Semaphore,
    max: usize,
    min: usize,
    idle_timeout: Duration,
    created: Instant,
    total: AtomicUsize,
    last_used: AtomicU64,
    acquire_count: AtomicU64,
    acquire_nanos: AtomicU64,
    empty_acquire_count: AtomicU64,
    empty_wait_nanos: AtomicU64,
    canceled_acquire_count: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default)]
struct PoolStat {
    acquired: usize,
    total: usize,
    max: usize,
    acquire_count: u64,
    acquire_duration: Duration,
    empty_acquire_count: u64,
    empty_wait: Duration,
    canceled_acquire_count: u64,
}

struct CancelGuard<'a>(&'a AtomicU64, bool);

impl Drop for CancelGuard<'_> {
    fn drop(&mut self) {
        if !self.1 {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

impl Pool {
    fn new(max: usize, min: usize, idle_timeout: Duration) -> Self {
        let min = min.min(max);
        Self {
            conns: Semaphore::new(max),
            max,
            min,
            idle_timeout,
            created: Instant::now(),
            total: AtomicUsize::new(min),
            last_used: AtomicU64::new(0),
            acquire_count: AtomicU64::new(0),
            acquire_nanos: AtomicU64::new(0),
            empty_acquire_count: AtomicU64::new(0),
            empty_wait_nanos: AtomicU64::new(0),
            canceled_acquire_count: AtomicU64::new(0),
        }
    }

    async fn acquire(&self) -> Result<SemaphorePermit<'_>, WriteError> {
        let start = Instant::now();
        let exhausted = self.conns.available_permits() == 0;
        let mut guard = CancelGuard(&self.canceled_acquire_count, false);
        let permit = self.conns.acquire().await.map_err(|_| WriteError::Cancelled)?;
        guard.1 = true;
        let waited = nanos(start.elapsed());
        let acquired = self.acquired();
        let max = self.max;
        let grew = self.total.fetch_max(acquired.min(max), Ordering::Relaxed) < acquired;
        self.acquire_count.fetch_add(1, Ordering::Relaxed);
        self.acquire_nanos.fetch_add(waited, Ordering::Relaxed);
        if grew || exhausted {
            self.empty_acquire_count.fetch_add(1, Ordering::Relaxed);
            self.empty_wait_nanos.fetch_add(waited, Ordering::Relaxed);
        }
        self.last_used
            .store(nanos(self.created.elapsed()), Ordering::Relaxed);
        Ok(permit)
    }

    fn acquired(&self) -> usize {
        self.max.saturating_sub(self.conns.available_permits())
    }

    fn stat(&self) -> PoolStat {
        let acquired = self.acquired();
        let idle_for = nanos(self.created.elapsed()).saturating_sub(self.last_used.load(Ordering::Relaxed));
        if Duration::from_nanos(idle_for) >= self.idle_timeout {
            self.total.store(self.min.max(acquired), Ordering::Relaxed);
        }
        PoolStat {
            acquired,
            total: self.total.load(Ordering::Relaxed).max(acquired),
            max: self.max,
            acquire_count: self.acquire_count.load(Ordering::Relaxed),
            acquire_duration: Duration::from_nanos(self.acquire_nanos.load(Ordering::Relaxed)),
            empty_acquire_count: self.empty_acquire_count.load(Ordering::Relaxed),
            empty_wait: Duration::from_nanos(self.empty_wait_nanos.load(Ordering::Relaxed)),
            canceled_acquire_count: self.canceled_acquire_count.load(Ordering::Relaxed),
        }
    }
}

const KILL_TIMEOUT: Duration = Duration::from_secs(5);

// ClickHouse keeps executing an HTTP INSERT whose body it has received after the client goes away, so an attempt
// abandoned on timeout or shutdown would still commit and its retry would write the rows a second time. ch-go
// cancels the query on the server instead, which this does with `KILL QUERY`. A server that stops reading its
// sockets runs every request it has buffered once it resumes, so after an abandoned insert the next one waits for
// a `SELECT 1` answer before sending its rows.
#[derive(Default)]
struct Abandoned {
    kills: Mutex<tokio::task::JoinSet<()>>,
    probe_first: AtomicBool,
}

struct KillOnDrop {
    client: Client,
    query_id: Option<String>,
    abandoned: Arc<Abandoned>,
}

impl KillOnDrop {
    fn disarm(mut self) {
        self.query_id = None;
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let Some(query_id) = self.query_id.take() else {
            return;
        };
        self.abandoned.probe_first.store(true, Ordering::Relaxed);
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let mut kills = self
            .abandoned
            .kills
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while kills.try_join_next().is_some() {}
        kills.spawn_on(kill_query(self.client.clone(), query_id), &runtime);
    }
}

async fn kill_query(client: Client, query_id: String) {
    let kill = client
        .query("KILL QUERY WHERE query_id = ? SYNC")
        .bind(query_id.as_str())
        .execute();
    match tokio::time::timeout(KILL_TIMEOUT, kill).await {
        Ok(Ok(())) => tracing::debug!(component = COMPONENT, query_id, "Cancelled abandoned insert"),
        Ok(Err(e)) => {
            tracing::debug!(component = COMPONENT, query_id, error = %e, "Failed to cancel abandoned insert");
        }
        Err(_) => tracing::debug!(
            component = COMPONENT,
            query_id,
            "Timed out cancelling abandoned insert"
        ),
    }
}

struct TableWriter {
    table: String,
    base_table: &'static str,
    config: TableConfig,
    route: Option<Arc<dyn Route>>,
    limiter: Option<AdaptiveLimiter>,
    sampler: LogSampler,
    insert_target: String,
}

#[derive(Debug, clickhouse::Row, Deserialize)]
struct TableColumn {
    table: String,
    name: String,
}

#[derive(Debug, clickhouse::Row, Deserialize)]
struct TableName {
    name: String,
}

fn quote_ident(s: &str) -> String {
    format!("`{}`", s.replace('\\', "\\\\").replace('`', "\\`"))
}

impl Writer {
    pub fn new(cfg: &ClickHouseConfig, metrics: Arc<Metrics>) -> Result<Self> {
        let endpoint = dsn::parse(&cfg.dsn, &cfg.tls)
            .map_err(|e| anyhow::anyhow!("parsing clickhouse DSN for ch-go backend: {e}"))?;
        cfg.chgo
            .validate()
            .map_err(|e| anyhow::anyhow!("validating clickhouse ch-go config: {e}"))?;
        let client = if endpoint.url.starts_with("https://") {
            let connector = tls::connector(&cfg.tls).map_err(|e| {
                anyhow::anyhow!("parsing clickhouse DSN for ch-go backend: resolving TLS config: {e}")
            })?;
            Client::with_http_client(
                hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
                    .pool_idle_timeout(HTTP_POOL_IDLE_TIMEOUT)
                    .build(connector),
            )
        } else {
            Client::default()
        };
        let client = client
            .with_url(&endpoint.url)
            .with_user(&endpoint.user)
            .with_password(&endpoint.password)
            .with_database(&endpoint.database)
            .with_validation(false);
        let max_conns = usize::try_from(cfg.chgo.max_conns).unwrap_or(64).max(1);
        let min_conns = usize::try_from(cfg.chgo.min_conns).unwrap_or(0);
        Ok(Self {
            cfg: cfg.clone(),
            chgo: cfg.chgo.clone(),
            metrics,
            client,
            database: endpoint.database,
            routes: HashMap::new(),
            tables: RwLock::new(HashMap::new()),
            pool: Pool::new(max_conns, min_conns, cfg.chgo.conn_max_idle_time.get()),
            stop: watch::channel(false).0,
            stopped: AtomicBool::new(false),
            metrics_task: Mutex::new(None),
            abandoned: Arc::default(),
        })
    }

    pub fn register_routes(&mut self, routes: &[Arc<dyn Route>]) {
        for r in routes {
            self.routes.insert(r.table_name(), r.clone());
        }
        tracing::info!(
            component = COMPONENT,
            tables_with_batch = self.routes.len(),
            "Registered columnar batch factories"
        );
    }

    pub async fn start(self: &Arc<Self>) -> Result<()> {
        self.do_with_retry("dial_pool", || async {
            let _conn = self.pool.acquire().await?;
            self.client
                .query("SELECT 1")
                .execute()
                .await
                .map_err(|e| WriteError::from_client(&e))
        })
        .await
        .map_err(|e| anyhow::anyhow!("opening ch-go connection pool: {e}"))?;
        self.start_pool_metrics();
        tracing::info!(
            component = COMPONENT,
            max_conns = self.chgo.max_conns,
            min_conns = self.chgo.min_conns,
            "ch-go ClickHouse connection pool established"
        );
        if let Err(e) = self.validate_tables().await {
            self.stop_pool_metrics().await;
            bail!("validating clickhouse tables: {e}");
        }
        if let Err(e) = self.validate_columns().await {
            self.stop_pool_metrics().await;
            bail!("validating clickhouse columns: {e}");
        }
        Ok(())
    }

    pub async fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        tracing::info!(component = COMPONENT, "Stopping ch-go writer");
        self.stop_pool_metrics().await;
        let mut kills = std::mem::take(
            &mut *self
                .abandoned
                .kills
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        while kills.join_next().await.is_some() {}
    }

    fn start_pool_metrics(self: &Arc<Self>) {
        let interval = self.chgo.pool_metrics_interval.get();
        if interval.is_zero() {
            return;
        }
        let writer = Arc::downgrade(self);
        let mut stop = self.stop.subscribe();
        let task = tokio::spawn(async move {
            let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
            let mut prev = PoolStat::default();
            loop {
                tokio::select! {
                    _ = ticker.tick() => {}
                    _ = stop.changed() => return,
                }
                let Some(w) = writer.upgrade() else {
                    return;
                };
                prev = w.collect_pool_metrics(prev);
            }
        });
        *self
            .metrics_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(task);
    }

    async fn stop_pool_metrics(&self) {
        let task = self
            .metrics_task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(task) = task {
            let _ = self.stop.send(true);
            let _ = task.await;
        }
    }

    fn collect_pool_metrics(&self, prev: PoolStat) -> PoolStat {
        let stat = self.pool.stat();
        let m = &self.metrics;
        m.chgo_pool_acquired_resources.set(stat.acquired as f64);
        m.chgo_pool_idle_resources
            .set(stat.total.saturating_sub(stat.acquired) as f64);
        m.chgo_pool_constructing_resources.set(0.0);
        m.chgo_pool_total_resources.set(stat.total as f64);
        m.chgo_pool_max_resources.set(stat.max as f64);
        m.chgo_pool_acquire_duration
            .set(stat.acquire_duration.as_secs_f64());
        m.chgo_pool_empty_acquire_wait_time
            .set(stat.empty_wait.as_secs_f64());
        m.chgo_pool_acquire_total
            .inc_by(stat.acquire_count.saturating_sub(prev.acquire_count) as f64);
        m.chgo_pool_empty_acquire_total
            .inc_by(stat.empty_acquire_count.saturating_sub(prev.empty_acquire_count) as f64);
        m.chgo_pool_canceled_acquire_total.inc_by(
            stat.canceled_acquire_count
                .saturating_sub(prev.canceled_acquire_count) as f64,
        );
        for (table, limit, inflight, queued) in self.limiter_stats() {
            m.adaptive_limiter_limit
                .with_label_values(&[table.as_str()])
                .set(limit as f64);
            m.adaptive_limiter_inflight
                .with_label_values(&[table.as_str()])
                .set(inflight as f64);
            m.adaptive_limiter_queued
                .with_label_values(&[table.as_str()])
                .set(queued as f64);
        }
        stat
    }

    pub async fn ping(&self) -> Result<()> {
        let _conn = self.pool.acquire().await?;
        self.client.query("SELECT 1").execute().await?;
        Ok(())
    }

    async fn validate_tables(&self) -> Result<()> {
        let existing: HashSet<String> = self
            .do_with_retry("validate_tables", || async {
                let _conn = self.pool.acquire().await?;
                self.client
                    .query("SELECT name FROM system.tables WHERE database = ?")
                    .bind(&self.database)
                    .fetch_all::<TableName>()
                    .await
                    .map_err(|e| WriteError::from_client(&e))
            })
            .await?
            .into_iter()
            .map(|t| t.name)
            .collect();
        let mut missing: Vec<String> = self
            .routes
            .keys()
            .map(|t| format!("{t}{}", self.cfg.table_suffix))
            .filter(|t| !existing.contains(t))
            .collect();
        missing.sort();
        if missing.is_empty() {
            tracing::info!(
                component = COMPONENT,
                tables_checked = self.routes.len(),
                "All registered route tables exist in ClickHouse"
            );
            return Ok(());
        }
        for table in &missing {
            tracing::warn!(component = COMPONENT, table = %table, table_suffix = %self.cfg.table_suffix, database = %self.database, "Registered route table does not exist in ClickHouse — INSERTs to this table will be permanently dropped");
        }
        if !self.cfg.fail_on_missing_tables {
            tracing::warn!(
                component = COMPONENT,
                missing_count = missing.len(),
                total_checked = self.routes.len(),
                "Some registered route tables are missing — data for these tables will be silently dropped (failOnMissingTables is disabled)"
            );
            return Ok(());
        }
        bail!(
            "clickhouse: {} registered route table(s) missing in database {:?} (set failOnMissingTables: false to downgrade to warnings)",
            missing.len(),
            self.database
        )
    }

    async fn validate_columns(&self) -> Result<()> {
        if self.routes.is_empty() {
            return Ok(());
        }
        let targets: Vec<String> = self
            .routes
            .keys()
            .map(|t| format!("{t}{}", self.cfg.table_suffix))
            .collect();
        let rows = self
            .do_with_retry("validate_columns", || async {
                let _conn = self.pool.acquire().await?;
                self.client
                    .query("SELECT table, name FROM system.columns WHERE database = ? AND table IN ?")
                    .bind(&self.database)
                    .bind(&targets)
                    .fetch_all::<TableColumn>()
                    .await
                    .map_err(|e| WriteError::from_client(&e))
            })
            .await?;
        let mut actual: HashMap<String, HashSet<String>> = HashMap::new();
        for r in rows {
            actual.entry(r.table).or_default().insert(r.name);
        }
        let mut problems: Vec<(String, Vec<&str>)> = Vec::new();
        for (base, route) in &self.routes {
            let target = format!("{base}{}", self.cfg.table_suffix);
            let Some(existing) = actual.get(&target) else {
                continue;
            };
            let mut missing: Vec<&str> = route
                .columns()
                .iter()
                .copied()
                .filter(|c| !existing.contains(*c))
                .collect();
            if !missing.is_empty() {
                missing.sort_unstable();
                problems.push((target, missing));
            }
        }
        problems.sort();
        if problems.is_empty() {
            tracing::info!(
                component = COMPONENT,
                tables_checked = self.routes.len(),
                "All registered route columns exist in ClickHouse"
            );
            return Ok(());
        }
        for (table, missing) in &problems {
            tracing::error!(component = COMPONENT, table = %table, missing_columns = ?missing, missing_count = missing.len(), database = %self.database, "Registered route writes columns that the target table is missing — INSERTs to this table will fail");
        }
        if !self.cfg.fail_on_missing_tables {
            tracing::warn!(
                component = COMPONENT,
                tables_with_missing_columns = problems.len(),
                "Continuing despite column mismatch — INSERTs to affected tables will fail (failOnMissingTables is disabled)"
            );
            return Ok(());
        }
        bail!(
            "clickhouse: {} table(s) have route columns missing from the target schema in database {:?} — apply the matching migration before deploying this binary (set failOnMissingTables: false to downgrade to warnings)",
            problems.len(),
            self.database
        )
    }

    fn table_writer(&self, base: &'static str) -> Arc<TableWriter> {
        let table = format!("{base}{}", self.cfg.table_suffix);
        if let Some(tw) = self
            .tables
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&table)
        {
            return tw.clone();
        }
        let mut tables = self
            .tables
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(tw) = tables.get(&table) {
            return tw.clone();
        }
        let route = self.routes.get(base).cloned();
        let columns = route.as_ref().map_or_default(|r| {
            r.columns()
                .iter()
                .map(|c| quote_ident(c))
                .collect::<Vec<_>>()
                .join(", ")
        });
        let tw = Arc::new(TableWriter {
            insert_target: format!("{} ({columns})", quote_ident(&table)),
            table: table.clone(),
            base_table: base,
            config: self.cfg.table_config_for(base),
            limiter: AdaptiveLimiter::new(&self.chgo.adaptive_limiter),
            route,
            sampler: LogSampler::new(Duration::from_secs(30)),
        });
        tracing::info!(component = COMPONENT, table = %table, has_batch_factory = tw.route.is_some(), "Created ch-go table writer");
        tables.insert(table, tw.clone());
        tw
    }

    pub fn limiter_stats(&self) -> Vec<(String, usize, usize, usize)> {
        self.tables
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .values()
            .filter_map(|tw| {
                tw.limiter.as_ref().map(|l| {
                    let (limit, inflight, queued) = l.stats();
                    (tw.table.clone(), limit, inflight, queued)
                })
            })
            .collect()
    }

    pub async fn flush_table_events(self: &Arc<Self>, table_events: TableEvents) -> FlushResult {
        let mut tasks = tokio::task::JoinSet::new();
        for (base, events) in table_events {
            if events.is_empty() {
                continue;
            }
            let tw = self.table_writer(base);
            let writer = self.clone();
            tasks.spawn(async move {
                let out = writer.flush_table(&tw, &events).await;
                (tw.base_table, out)
            });
        }
        let mut result = FlushResult::default();
        while let Some(joined) = tasks.join_next().await {
            match joined {
                Ok((base, (invalid, err))) => {
                    result.invalid_events.extend(invalid);
                    if let Err(e) = err {
                        result.table_errors.insert(base.to_string(), e);
                    }
                }
                Err(e) => {
                    result.table_errors.insert(
                        "unknown".into(),
                        TableWriteError {
                            table: "unknown".into(),
                            cause: WriteError::Other(format!("flush task failed: {e}")),
                        },
                    );
                }
            }
        }
        result
    }

    fn table_error(tw: &TableWriter, cause: WriteError) -> TableWriteError {
        TableWriteError {
            table: tw.base_table.to_string(),
            cause,
        }
    }

    async fn flush_table(
        &self,
        tw: &TableWriter,
        events: &[Arc<DecoratedEvent>],
    ) -> (Vec<Arc<DecoratedEvent>>, Result<(), TableWriteError>) {
        let start = Instant::now();
        let mut invalid = Vec::new();
        let Some(route) = tw.route.as_ref() else {
            tracing::error!(component = COMPONENT, table = %tw.table, events = events.len(), "No columnar batch factory registered");
            self.metrics
                .write_errors
                .with_label_values(&[tw.table.as_str()])
                .inc_by(events.len() as f64);
            return (
                invalid,
                Err(Self::table_error(
                    tw,
                    WriteError::InputPrep(format!("no columnar batch factory for {}", tw.table)),
                )),
            );
        };
        let canonical = tw.base_table.starts_with("canonical_");
        let (block, rows) = {
            let mut batch = route.new_batch();
            let mut flatten_errs = 0usize;
            let mut last_err: Option<FlattenError> = None;
            for event in events {
                let Err(err) = batch.flatten_to(event) else {
                    continue;
                };
                self.metrics
                    .write_errors
                    .with_label_values(&[tw.table.as_str()])
                    .inc();
                if err.is_invalid() {
                    let (ok, suppressed) = tw.sampler.allow("invalid_event");
                    if ok {
                        let json = serde_json::to_string(event.as_ref()).ok();
                        let suppressed = (suppressed > 0).then_some(suppressed);
                        let client_name = event
                            .meta
                            .as_ref()
                            .and_then(|m| m.client.as_ref())
                            .map(|c| c.name.as_str());
                        if canonical {
                            tracing::error!(component = COMPONENT, table = %tw.table, error = %err, event_name = %event_name_str(event), canonical, client_name, suppressed, event_json = json, "Halting on invalid canonical event (refusing to advance past a gap)");
                        } else {
                            tracing::warn!(component = COMPONENT, table = %tw.table, error = %err, event_name = %event_name_str(event), canonical, client_name, suppressed, event_json = json, "Skipping invalid event");
                        }
                    }
                    if canonical {
                        return (
                            invalid,
                            Err(Self::table_error(
                                tw,
                                WriteError::InvalidCanonical(err.to_string()),
                            )),
                        );
                    }
                    invalid.push(event.clone());
                    continue;
                }
                flatten_errs += 1;
                if !tw.config.skip_flatten_errors {
                    let (ok, suppressed) = tw.sampler.allow("flatten_error");
                    if ok {
                        let json = serde_json::to_string(event.as_ref()).ok();
                        let suppressed = (suppressed > 0).then_some(suppressed);
                        tracing::error!(component = COMPONENT, table = %tw.table, error = %err, events = events.len(), event_name = %event_name_str(event), suppressed, event_json = json, "Flatten failed (fail-fast)");
                    }
                    return (
                        invalid,
                        Err(Self::table_error(tw, WriteError::Flatten(err.to_string()))),
                    );
                }
                last_err = Some(err);
            }
            if flatten_errs > 0 && tw.config.skip_flatten_errors {
                tracing::warn!(component = COMPONENT, table = %tw.table, error = last_err.as_ref().map(ToString::to_string), failed = flatten_errs, total = events.len(), "Skipped unflattenable events");
            }
            if flatten_errs == events.len() {
                return (
                    invalid,
                    Err(Self::table_error(
                        tw,
                        WriteError::InputPrep(format!(
                            "all {} events failed FlattenTo for {}",
                            events.len(),
                            tw.table
                        )),
                    )),
                );
            }
            let rows = batch.rows();
            if rows == 0 {
                return (invalid, Ok(()));
            }
            match batch.input() {
                Ok(block) => (block, rows),
                Err(e) => {
                    self.metrics
                        .write_errors
                        .with_label_values(&[tw.table.as_str()])
                        .inc_by(rows as f64);
                    return (
                        invalid,
                        Err(Self::table_error(
                            tw,
                            WriteError::Other(format!("building block for {}: {e}", tw.table)),
                        )),
                    );
                }
            }
        };

        let op = format!("insert_{}", tw.table);
        let res = self
            .do_with_retry(&op, || async {
                match &tw.limiter {
                    None => self.insert(tw, &block).await,
                    Some(limiter) => {
                        let Ok(permit) = limiter.acquire().await else {
                            self.metrics
                                .adaptive_limiter_rejections
                                .with_label_values(&[tw.table.as_str()])
                                .inc();
                            return Err(WriteError::LimiterRejected);
                        };
                        let r = self.insert(tw, &block).await;
                        if r.is_ok() {
                            permit.record();
                        } else {
                            permit.drop_failed();
                        }
                        r
                    }
                }
            })
            .await;
        if let Err(e) = res {
            tracing::error!(component = COMPONENT, table = %tw.table, error = %e, rows, "Failed to send ch-go batch");
            self.metrics
                .write_errors
                .with_label_values(&[tw.table.as_str()])
                .inc_by(rows as f64);
            let cause = match e {
                WriteError::ClickHouse { code, message } => WriteError::ClickHouse {
                    code,
                    message: format!("sending ch-go batch for {}: {message}", tw.table),
                },
                other => other,
            };
            return (invalid, Err(Self::table_error(tw, cause)));
        }
        let elapsed = start.elapsed();
        self.metrics
            .rows_written
            .with_label_values(&[tw.table.as_str()])
            .inc_by(rows as f64);
        self.metrics
            .write_duration
            .with_label_values(&[tw.table.as_str()])
            .observe(elapsed.as_secs_f64());
        self.metrics
            .batch_size
            .with_label_values(&[tw.table.as_str()])
            .observe(rows as f64);
        tracing::debug!(component = COMPONENT, table = %tw.table, rows, events = events.len(), duration = nanos(elapsed), "Flushed ch-go batch");
        (invalid, Ok(()))
    }

    async fn insert(&self, tw: &TableWriter, block: &Block) -> Result<(), WriteError> {
        let _conn = self.pool.acquire().await?;
        if self.abandoned.probe_first.load(Ordering::Relaxed) {
            self.client
                .query("SELECT 1")
                .execute()
                .await
                .map_err(|e| WriteError::from_client(&e))?;
            self.abandoned.probe_first.store(false, Ordering::Relaxed);
        }
        let query_id = uuid::Uuid::new_v4().to_string();
        let mut insert = self.client.insert_native_unescaped(&tw.insert_target);
        for (k, v) in &tw.config.insert_settings {
            insert = insert.with_setting(k.clone(), setting_value(v));
        }
        insert = insert.with_setting("query_id", query_id.clone());
        let in_flight = KillOnDrop {
            client: self.client.clone(),
            query_id: Some(query_id),
            abandoned: self.abandoned.clone(),
        };
        let res = async {
            insert
                .write(block)
                .await
                .map_err(|e| WriteError::from_client(&e))?;
            insert.end().await.map_err(|e| WriteError::from_client(&e))
        }
        .await;
        in_flight.disarm();
        res
    }

    async fn do_with_retry<T, F, Fut>(&self, operation: &str, mut f: F) -> Result<T, WriteError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, WriteError>>,
    {
        let max = u32::try_from(self.chgo.max_retries).unwrap_or(0);
        let mut last: Option<WriteError> = None;
        for attempt in 0..=max {
            if attempt > 0 {
                self.metrics.write_retries.with_label_values(&[operation]).inc();
                let delay = self
                    .chgo
                    .retry_base_delay
                    .get()
                    .saturating_mul(1 << (attempt - 1).min(30))
                    .min(self.chgo.retry_max_delay.get());
                tracing::debug!(
                    component = COMPONENT,
                    operation,
                    attempt,
                    max,
                    delay = nanos(delay),
                    error = last.as_ref().map(ToString::to_string),
                    "Retrying ch-go operation after transient error"
                );
                tokio::time::sleep(delay).await;
            }
            let res = if self.chgo.query_timeout.get().is_zero() {
                f().await
            } else {
                match tokio::time::timeout(self.chgo.query_timeout.get(), f()).await {
                    Ok(r) => r,
                    Err(_) => Err(WriteError::Timeout),
                }
            };
            match res {
                Ok(v) => return Ok(v),
                Err(e) => {
                    if matches!(e, WriteError::LimiterRejected) || !e.is_retryable() {
                        return Err(e);
                    }
                    last = Some(e);
                }
            }
        }
        let last = last.unwrap_or(WriteError::Other("unknown".into()));
        let message = format!(
            "ch-go operation {operation:?} exceeded max retries ({}): {last}",
            self.chgo.max_retries
        );
        Err(match last {
            WriteError::ClickHouse { code, .. } => WriteError::ClickHouse { code, message },
            WriteError::Transport(_) | WriteError::Timeout => WriteError::Transport(message),
            _ => WriteError::Other(message),
        })
    }
}
