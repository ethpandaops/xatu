use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::Result;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::config::{TlsConfig, WriterConfig};
use crate::dsn::{Endpoint, Protocol};
use crate::native::{self, Connector, Row};
use crate::{WriteError, tls};

const HTTP_POOL_IDLE_TIMEOUT: Duration = Duration::from_secs(2);

/// A `ClickHouse` client for a writer DSN: the native protocol for native DSNs and
/// the HTTP interface for `http://` and `https://` DSNs. Queries run on pooled
/// connections, with the `chgo` block's pool limits and the `chgo_pool_*` statistics.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

struct Inner {
    backend: Backend,
    database: String,
    pool: Pool,
}

enum Backend {
    Http(clickhouse::Client),
    Native(Connector),
}

/// A block serialized for the client's protocol.
pub(crate) enum Payload {
    Http(clickhouse::native::Block),
    Native(clickhouse_c::PreparedBlock),
}

enum Conn {
    Http,
    Native(native::Conn),
}

/// Escapes `s` as a `ClickHouse` string literal.
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn http_client(endpoint: &Endpoint, tls: &TlsConfig) -> Result<clickhouse::Client> {
    let client = if endpoint.secure {
        clickhouse::Client::with_http_client(
            hyper_util::client::legacy::Client::builder(hyper_util::rt::TokioExecutor::new())
                .pool_idle_timeout(HTTP_POOL_IDLE_TIMEOUT)
                .build(tls::connector(tls)?),
        )
    } else {
        clickhouse::Client::default()
    };
    Ok(client
        .with_url(endpoint.url())
        .with_user(&endpoint.user)
        .with_password(&endpoint.password)
        .with_database(&endpoint.database)
        .with_validation(false))
}

fn http_sql(sql: &str) -> String {
    sql.replace('?', "??")
}

impl Client {
    /// A client for `endpoint` with the default pool and timeouts.
    pub fn new(endpoint: &Endpoint, tls: &TlsConfig) -> Result<Self> {
        Self::with_config(endpoint, tls, &WriterConfig::default())
    }

    pub(crate) fn with_config(endpoint: &Endpoint, tls: &TlsConfig, settings: &WriterConfig) -> Result<Self> {
        let backend = match endpoint.protocol {
            Protocol::Http => Backend::Http(http_client(endpoint, tls)?),
            Protocol::Native => Backend::Native(Connector {
                address: endpoint.address(),
                host: endpoint.host.clone(),
                tls: if endpoint.secure {
                    Some(Arc::new(tls::client_config(tls)?))
                } else {
                    None
                },
                database: endpoint.database.clone(),
                user: endpoint.user.clone(),
                password: endpoint.password.clone(),
                dial_timeout: settings.dial_timeout.get(),
                read_timeout: settings.read_timeout.get(),
            }),
        };
        Ok(Self {
            inner: Arc::new(Inner {
                backend,
                database: endpoint.database.clone(),
                pool: Pool::new(settings),
            }),
        })
    }

    pub fn protocol(&self) -> Protocol {
        match self.inner.backend {
            Backend::Http(_) => Protocol::Http,
            Backend::Native(_) => Protocol::Native,
        }
    }

    pub fn database(&self) -> &str {
        &self.inner.database
    }

    /// The same server and credentials with `database` selected, on a new pool.
    #[must_use]
    pub fn with_database(&self, database: &str) -> Self {
        let backend = match &self.inner.backend {
            Backend::Http(c) => Backend::Http(c.clone().with_database(database)),
            Backend::Native(c) => Backend::Native(Connector {
                database: database.to_string(),
                ..c.clone()
            }),
        };
        Self {
            inner: Arc::new(Inner {
                backend,
                database: database.to_string(),
                pool: Pool::new_like(&self.inner.pool),
            }),
        }
    }

    pub async fn execute(&self, sql: &str) -> Result<(), WriteError> {
        self.acquire().await?.execute(sql).await
    }

    pub async fn fetch_all<T: Row>(&self, sql: &str) -> Result<Vec<T>, WriteError> {
        self.acquire().await?.fetch_all(sql).await
    }

    pub async fn fetch_optional<T: Row>(&self, sql: &str) -> Result<Option<T>, WriteError> {
        Ok(self.fetch_all(sql).await?.into_iter().next())
    }

    pub(crate) async fn acquire(&self) -> Result<Lease<'_>, WriteError> {
        let pool = &self.inner.pool;
        let start = Instant::now();
        let mut cancelled = CancelGuard(&pool.canceled_acquire_count, true);
        let permit = pool.permits.acquire().await.map_err(|_| WriteError::Cancelled)?;
        let (conn, created) = if let Some(idle) = pool.take_reusable() {
            (idle.conn, idle.created)
        } else {
            let constructing = Constructing::new(&pool.constructing);
            let dialed = match &self.inner.backend {
                Backend::Http(_) => Ok(Conn::Http),
                Backend::Native(c) => c.connect().await.map(Conn::Native),
            };
            drop(constructing);
            let conn = match dialed {
                Ok(conn) => conn,
                Err(e) => {
                    cancelled.1 = false;
                    return Err(e);
                }
            };
            pool.open.fetch_add(1, Ordering::Relaxed);
            pool.empty_acquire_count.fetch_add(1, Ordering::Relaxed);
            pool.empty_wait_nanos
                .fetch_add(nanos(start.elapsed()), Ordering::Relaxed);
            (conn, Instant::now())
        };
        cancelled.1 = false;
        pool.acquire_count.fetch_add(1, Ordering::Relaxed);
        pool.acquire_nanos
            .fetch_add(nanos(start.elapsed()), Ordering::Relaxed);
        Ok(Lease {
            client: self,
            _permit: permit,
            conn: Some(conn),
            created,
            keep: false,
        })
    }

    /// Cancels the query `query_id` on the server with `KILL QUERY`, outside the pool.
    pub(crate) async fn kill_query(&self, query_id: &str) -> Result<(), WriteError> {
        let sql = format!("KILL QUERY WHERE query_id = {} SYNC", quote(query_id));
        match &self.inner.backend {
            Backend::Http(c) => c
                .query(&http_sql(&sql))
                .execute()
                .await
                .map_err(|e| WriteError::from_client(&e)),
            Backend::Native(c) => c.connect().await?.query(&sql).await.map(drop),
        }
    }

    pub(crate) fn pool_stat(&self) -> PoolStat {
        self.inner.pool.stat()
    }
}

/// A pooled connection, returned to the pool when it is dropped after a query
/// that left it usable.
pub(crate) struct Lease<'a> {
    client: &'a Client,
    _permit: SemaphorePermit<'a>,
    conn: Option<Conn>,
    created: Instant,
    keep: bool,
}

impl Lease<'_> {
    fn http(&self) -> Option<&clickhouse::Client> {
        match &self.client.inner.backend {
            Backend::Http(c) => Some(c),
            Backend::Native(_) => None,
        }
    }

    fn native(&mut self) -> Result<&mut native::Conn, WriteError> {
        match &mut self.conn {
            Some(Conn::Native(c)) => Ok(c),
            _ => Err(WriteError::Other("no native connection".into())),
        }
    }

    /// Closes the connection instead of returning it to the pool.
    pub(crate) fn close(&mut self) {
        if self.conn.take().is_some() {
            self.client.inner.pool.open.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn finish<T>(&mut self, res: Result<T, WriteError>) -> Result<T, WriteError> {
        self.keep = matches!(res, Ok(_) | Err(WriteError::ClickHouse { .. }));
        if matches!(res, Err(WriteError::Transport(_))) {
            self.client.inner.pool.clear_idle();
        }
        res
    }

    pub(crate) async fn execute(&mut self, sql: &str) -> Result<(), WriteError> {
        self.keep = false;
        let res = match self.http() {
            Some(c) => c
                .query(&http_sql(sql))
                .execute()
                .await
                .map_err(|e| WriteError::from_client(&e)),
            None => match self.native() {
                Ok(conn) => conn.query(sql).await.map(drop),
                Err(e) => Err(e),
            },
        };
        self.finish(res)
    }

    pub(crate) async fn fetch_all<T: Row>(&mut self, sql: &str) -> Result<Vec<T>, WriteError> {
        self.keep = false;
        let res = match self.http() {
            Some(c) => c
                .query(&http_sql(sql))
                .fetch_all::<T>()
                .await
                .map_err(|e| WriteError::from_client(&e)),
            None => match self.native() {
                Ok(conn) => conn.query(sql).await.and_then(|blocks| native::rows(&blocks)),
                Err(e) => Err(e),
            },
        };
        self.finish(res)
    }

    /// Inserts `payload` into `target` (`table (columns)`, listing `columns`) with `settings`, as
    /// query `query_id`.
    pub(crate) async fn insert(
        &mut self,
        target: &str,
        columns: &[&str],
        settings: &[(String, String)],
        query_id: &str,
        payload: &Payload,
    ) -> Result<(), WriteError> {
        self.keep = false;
        let res = match (self.http(), payload) {
            (Some(c), Payload::Http(block)) => {
                let mut insert = c.insert_native_unescaped(target);
                for (k, v) in settings {
                    insert = insert.with_setting(k.clone(), v.clone());
                }
                insert = insert.with_setting("query_id", query_id.to_string());
                async {
                    insert
                        .write(block)
                        .await
                        .map_err(|e| WriteError::from_client(&e))?;
                    insert.end().await.map_err(|e| WriteError::from_client(&e))
                }
                .await
            }
            (None, Payload::Native(block)) => match self.native() {
                Ok(conn) => {
                    conn.insert(
                        &format!("INSERT INTO {target} VALUES"),
                        query_id,
                        settings,
                        columns,
                        block,
                    )
                    .await
                }
                Err(e) => Err(e),
            },
            _ => Err(WriteError::Other(
                "block does not match the client protocol".into(),
            )),
        };
        self.finish(res)
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let Some(conn) = self.conn.take() else {
            return;
        };
        let pool = &self.client.inner.pool;
        if self.keep && self.created.elapsed() < pool.max_lifetime {
            pool.idle
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Idle {
                    conn,
                    created: self.created,
                    last_used: Instant::now(),
                });
        } else {
            pool.open.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

struct Idle {
    conn: Conn,
    created: Instant,
    last_used: Instant,
}

// For the `chgo_pool_*` metrics: an acquire
// that finds no idle connection dials one (an empty acquire), connections older
// than `connMaxLifetime` close, and connections idle for `connMaxIdleTime`
// close down to `minConns`.
struct Pool {
    permits: Semaphore,
    max: usize,
    min: usize,
    max_lifetime: Duration,
    max_idle_time: Duration,
    idle: Mutex<Vec<Idle>>,
    open: AtomicUsize,
    constructing: AtomicUsize,
    acquire_count: AtomicU64,
    acquire_nanos: AtomicU64,
    empty_acquire_count: AtomicU64,
    empty_wait_nanos: AtomicU64,
    canceled_acquire_count: AtomicU64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PoolStat {
    pub(crate) acquired: usize,
    pub(crate) idle: usize,
    pub(crate) constructing: usize,
    pub(crate) total: usize,
    pub(crate) max: usize,
    pub(crate) acquire_count: u64,
    pub(crate) acquire_duration: Duration,
    pub(crate) empty_acquire_count: u64,
    pub(crate) empty_wait: Duration,
    pub(crate) canceled_acquire_count: u64,
}

struct CancelGuard<'a>(&'a AtomicU64, bool);

impl Drop for CancelGuard<'_> {
    fn drop(&mut self) {
        if self.1 {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}

struct Constructing<'a>(&'a AtomicUsize);

impl<'a> Constructing<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::Relaxed);
        Self(count)
    }
}

impl Drop for Constructing<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) fn nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

impl Pool {
    fn new(settings: &WriterConfig) -> Self {
        let max = usize::try_from(settings.max_conns).unwrap_or(64).max(1);
        let min = usize::try_from(settings.min_conns).unwrap_or(0).min(max);
        Self::with_limits(
            max,
            min,
            settings.conn_max_lifetime.get(),
            settings.conn_max_idle_time.get(),
        )
    }

    fn new_like(other: &Self) -> Self {
        Self::with_limits(other.max, other.min, other.max_lifetime, other.max_idle_time)
    }

    fn with_limits(max: usize, min: usize, max_lifetime: Duration, max_idle_time: Duration) -> Self {
        Self {
            permits: Semaphore::new(max),
            max,
            min,
            max_lifetime,
            max_idle_time,
            idle: Mutex::new(Vec::new()),
            open: AtomicUsize::new(0),
            constructing: AtomicUsize::new(0),
            acquire_count: AtomicU64::new(0),
            acquire_nanos: AtomicU64::new(0),
            empty_acquire_count: AtomicU64::new(0),
            empty_wait_nanos: AtomicU64::new(0),
            canceled_acquire_count: AtomicU64::new(0),
        }
    }

    fn expire(&self, idle: &mut Vec<Idle>) {
        let before = idle.len();
        let mut open = self.open.load(Ordering::Relaxed);
        idle.retain(|c| {
            let expired = c.created.elapsed() >= self.max_lifetime
                || (c.last_used.elapsed() >= self.max_idle_time && open > self.min);
            if expired {
                open = open.saturating_sub(1);
            }
            !expired
        });
        self.open.fetch_sub(before - idle.len(), Ordering::Relaxed);
    }

    fn take_idle(&self) -> Option<Idle> {
        let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
        self.expire(&mut idle);
        idle.pop()
    }

    fn take_reusable(&self) -> Option<Idle> {
        while let Some(mut idle) = self.take_idle() {
            if let Conn::Native(c) = &mut idle.conn
                && !c.is_idle()
            {
                self.open.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            return Some(idle);
        }
        None
    }

    fn clear_idle(&self) {
        let dropped = std::mem::take(&mut *self.idle.lock().unwrap_or_else(PoisonError::into_inner));
        self.open.fetch_sub(dropped.len(), Ordering::Relaxed);
    }

    fn stat(&self) -> PoolStat {
        let idle = {
            let mut idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner);
            self.expire(&mut idle);
            idle.len()
        };
        let constructing = self.constructing.load(Ordering::Relaxed);
        let open = self.open.load(Ordering::Relaxed);
        PoolStat {
            acquired: open.saturating_sub(idle),
            idle,
            constructing,
            total: open + constructing,
            max: self.max,
            acquire_count: self.acquire_count.load(Ordering::Relaxed),
            acquire_duration: Duration::from_nanos(self.acquire_nanos.load(Ordering::Relaxed)),
            empty_acquire_count: self.empty_acquire_count.load(Ordering::Relaxed),
            empty_wait: Duration::from_nanos(self.empty_wait_nanos.load(Ordering::Relaxed)),
            canceled_acquire_count: self.canceled_acquire_count.load(Ordering::Relaxed),
        }
    }
}
