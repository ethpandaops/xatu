use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use prometheus::CounterVec;
use redis::{
    AsyncCommands, ErrorKind, RedisResult, ServerErrorKind,
    aio::{ConnectionManager, ConnectionManagerConfig},
    cluster::ClusterClient,
    cluster_async::ClusterConnection,
};
use serde::{Deserialize, Serialize};
use tokio::sync::OnceCell;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    #[serde(rename = "type")]
    pub store_type: String,
    pub config: Option<serde_yaml::Value>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            store_type: "memory".into(),
            config: None,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.store_type == "unknown" {
            bail!("cache type is required");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub(crate) struct RedisConfig {
    address: String,
    prefix: String,
}

impl Default for RedisConfig {
    fn default() -> Self {
        Self {
            address: "redis://localhost:6379/0".into(),
            prefix: "xatu".into(),
        }
    }
}

struct Metrics {
    get: CounterVec,
    set: CounterVec,
}

static METRICS: LazyLock<Metrics> = LazyLock::new(|| {
    let l = &["type", "status"];
    Metrics {
        get: xatu_common::metrics::counter_vec(
            "xatu_server_store_cache_get_total",
            "Total number of get requests",
            l,
        ),
        set: xatu_common::metrics::counter_vec(
            "xatu_server_store_cache_set_total",
            "Total number of set requests",
            l,
        ),
    }
});

fn inc(c: &CounterVec, t: &str, status: &str) {
    c.with_label_values(&[t, status]).inc();
}

struct Cluster {
    client: ClusterClient,
    conn: OnceCell<ClusterConnection>,
}

struct Server {
    client: redis::Client,
    conn: Mutex<(u64, ConnectionManager)>,
}

const READ_ONLY_RETRIES: usize = 3;
const PRIMARY_DIALS: usize = 10;

async fn is_primary(conn: &mut ConnectionManager) -> RedisResult<bool> {
    let role: redis::Value = redis::cmd("ROLE").query_async(conn).await?;
    Ok(match role {
        redis::Value::Array(fields) => {
            matches!(fields.first(), Some(redis::Value::BulkString(b)) if b.as_slice() == b"master")
        }
        _ => false,
    })
}

impl Server {
    fn new(client: redis::Client) -> RedisResult<Self> {
        let conn = ConnectionManager::new_lazy_with_config(client.clone(), ConnectionManagerConfig::new())?;
        Ok(Self {
            client,
            conn: Mutex::new((0, conn)),
        })
    }

    fn conn(&self) -> (u64, ConnectionManager) {
        self.conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Replaces connection `generation` with one whose server reports the primary role, unless
    /// another caller already replaced it. Behind a load-balanced address that also routes to
    /// replicas, a fresh connection is dialled until one lands on the primary. A failed dial or
    /// `ROLE` (a user without `@admin` may not run it) counts as one more attempt, and when no
    /// attempt reaches the primary the newest connection replaces the current one anyway.
    async fn reconnect(&self, generation: u64) {
        let mut fresh = None;
        for _ in 0..PRIMARY_DIALS {
            let Ok(mut conn) =
                ConnectionManager::new_with_config(self.client.clone(), ConnectionManagerConfig::new()).await
            else {
                continue;
            };
            let primary = is_primary(&mut conn).await.unwrap_or(false);
            fresh = Some(conn);
            if primary {
                break;
            }
        }
        let Some(fresh) = fresh else {
            return;
        };
        let mut conn = self
            .conn
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if conn.0 == generation {
            *conn = (generation + 1, fresh);
        }
    }

    async fn run<T, F, Fut>(&self, op: F) -> RedisResult<T>
    where
        F: Fn(ConnectionManager) -> Fut,
        Fut: Future<Output = RedisResult<T>>,
    {
        let mut attempt = 0;
        loop {
            let (generation, conn) = self.conn();
            match op(conn).await {
                Err(e)
                    if e.kind() == ErrorKind::Server(ServerErrorKind::ReadOnly)
                        && attempt < READ_ONLY_RETRIES =>
                {
                    attempt += 1;
                    self.reconnect(generation).await;
                }
                res => return res,
            }
        }
    }
}

enum Redis {
    Server(Box<Server>),
    Cluster(Box<Cluster>),
}

impl Redis {
    async fn get(&self, key: &str) -> RedisResult<Option<String>> {
        match self {
            Self::Server(s) => s.run(|mut c| async move { c.get(key).await }).await,
            Self::Cluster(c) => {
                let mut c = c
                    .conn
                    .get_or_try_init(|| c.client.get_async_connection())
                    .await?
                    .clone();
                c.get(key).await
            }
        }
    }

    async fn pset_ex(&self, key: &str, value: &str, ms: u64) -> RedisResult<()> {
        match self {
            Self::Server(s) => {
                s.run(|mut c| async move { c.pset_ex(key, value, ms).await })
                    .await
            }
            Self::Cluster(c) => {
                let mut c = c
                    .conn
                    .get_or_try_init(|| c.client.get_async_connection())
                    .await?
                    .clone();
                c.pset_ex(key, value, ms).await
            }
        }
    }
}

enum Backend {
    Memory(Mutex<HashMap<String, (String, Instant)>>),
    Redis { prefix: String, conn: Redis },
}

/// The server's key/value cache (`memory`, `redis-server` or `redis-cluster`).
pub struct Cache {
    cache_type: &'static str,
    backend: Backend,
}

fn cluster_nodes(address: &str) -> Result<Vec<String>> {
    let (base, query) = address.split_once('?').unwrap_or((address, ""));
    let Some((scheme, rest)) = base.split_once("://") else {
        bail!(
            "invalid redis cluster address: {}",
            xatu_common::redact::origin(address)
        );
    };
    let (auth, hostpath) = match rest.rsplit_once('@') {
        Some((a, h)) => (format!("{a}@"), h),
        None => (String::new(), rest),
    };
    let host = hostpath.split('/').next().unwrap_or_default();
    let mut nodes = vec![format!("{scheme}://{auth}{host}")];
    for pair in query.split('&') {
        if let Some(addr) = pair.strip_prefix("addr=") {
            nodes.push(format!("{scheme}://{auth}{addr}"));
        }
    }
    Ok(nodes)
}

impl Cache {
    pub fn new(config: &Config) -> Result<Self> {
        match config.store_type.as_str() {
            "memory" => Ok(Self {
                cache_type: "memory",
                backend: Backend::Memory(Mutex::new(HashMap::new())),
            }),
            "redis-server" => {
                let c: RedisConfig = xatu_common::output::decode(&config.config)?;
                if c.address.is_empty() {
                    bail!("address is required");
                }
                let client = redis::Client::open(c.address.as_str())?;
                Ok(Self {
                    cache_type: "redis-server",
                    backend: Backend::Redis {
                        prefix: c.prefix,
                        conn: Redis::Server(Box::new(Server::new(client)?)),
                    },
                })
            }
            "redis-cluster" => {
                let c: RedisConfig = xatu_common::output::decode(&config.config)?;
                if c.address.is_empty() {
                    bail!("address is required");
                }
                let client = ClusterClient::new(cluster_nodes(&c.address)?)?;
                Ok(Self {
                    cache_type: "redis-cluster",
                    backend: Backend::Redis {
                        prefix: c.prefix,
                        conn: Redis::Cluster(Box::new(Cluster {
                            client,
                            conn: OnceCell::new(),
                        })),
                    },
                })
            }
            "unknown" => bail!("cache type is required"),
            other => bail!("cache type {other} is unknown"),
        }
    }

    pub fn spawn_janitor(self: &std::sync::Arc<Self>) {
        if !matches!(self.backend, Backend::Memory(_)) {
            return;
        }
        let this = std::sync::Arc::downgrade(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            loop {
                tick.tick().await;
                let Some(this) = this.upgrade() else {
                    return;
                };
                if let Backend::Memory(m) = &this.backend {
                    let now = Instant::now();
                    m.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .retain(|_, (_, exp)| *exp > now);
                }
            }
        });
    }

    /// Returns the stored value and whether it already existed. A missing key is set to `value`.
    pub async fn get_or_set(&self, key: &str, value: &str, ttl: Duration) -> Result<(String, bool)> {
        let m = &*METRICS;
        match &self.backend {
            Backend::Memory(map) => {
                let now = Instant::now();
                let mut map = map.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some((v, exp)) = map.get(key)
                    && *exp > now
                {
                    inc(&m.get, self.cache_type, "hit");
                    return Ok((v.clone(), true));
                }
                map.insert(key.to_string(), (value.to_string(), now + ttl));
                inc(&m.get, self.cache_type, "miss");
                inc(&m.set, self.cache_type, "ok");
                Ok((value.to_string(), false))
            }
            Backend::Redis { prefix, conn } => {
                let k = format!("{prefix}:{key}");
                let got = conn
                    .get(&k)
                    .await
                    .inspect_err(|_| inc(&m.get, self.cache_type, "error"))?;
                if let Some(v) = got {
                    inc(&m.get, self.cache_type, "hit");
                    return Ok((v, true));
                }
                inc(&m.get, self.cache_type, "miss");
                let ms = ttl.as_millis() as u64;
                conn.pset_ex(&k, value, ms)
                    .await
                    .inspect_err(|_| inc(&m.set, self.cache_type, "error"))?;
                inc(&m.set, self.cache_type, "ok");
                Ok((value.to_string(), false))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_url_expands_to_nodes() {
        let nodes = cluster_nodes("redis://u:p@h1:1/0?addr=h2:2&addr=h3:3").unwrap();
        assert_eq!(
            nodes,
            vec!["redis://u:p@h1:1", "redis://u:p@h2:2", "redis://u:p@h3:3"]
        );
    }

    #[test]
    fn invalid_cluster_addresses_leave_out_the_credentials() {
        let config = Config {
            store_type: "redis-cluster".into(),
            config: Some(
                serde_yaml::from_str(
                    "address: 'USERSECRET:PASSSECRET@h:6379/0?addr=h2:6379&password=QUERYSECRET'",
                )
                .unwrap(),
            ),
        };
        let Err(err) = Cache::new(&config) else {
            unreachable!("cluster address without a scheme");
        };
        assert_eq!(format!("{err:#}"), "invalid redis cluster address: h:6379");
    }

    #[tokio::test]
    async fn memory_get_or_set_reports_existing_keys() {
        let cache = Cache::new(&Config::default()).unwrap();
        let ttl = Duration::from_secs(60);
        assert_eq!(
            cache.get_or_set("k", "a", ttl).await.unwrap(),
            ("a".into(), false)
        );
        assert_eq!(cache.get_or_set("k", "b", ttl).await.unwrap(), ("a".into(), true));
    }

    #[tokio::test]
    async fn redis_cluster_connects_on_first_use() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let config = Config {
            store_type: "redis-cluster".into(),
            config: Some(serde_yaml::from_str(&format!("address: redis://{addr}")).unwrap()),
        };
        let cache = Cache::new(&config).unwrap();
        let ttl = Duration::from_secs(60);
        assert!(cache.get_or_set("k", "a", ttl).await.is_err());
        assert!(cache.get_or_set("k", "a", ttl).await.is_err());
    }

    async fn serve_replicas_then_primary(
        listener: tokio::net::TcpListener,
        replicas: usize,
        role_denied: bool,
    ) {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        for connection in 0.. {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut lines = BufReader::new(read).lines();
                while let Ok(Some(header)) = lines.next_line().await {
                    let Some(argc) = header.strip_prefix('*').and_then(|n| n.parse::<usize>().ok()) else {
                        return;
                    };
                    let mut args = Vec::with_capacity(argc);
                    for _ in 0..argc {
                        let (Ok(Some(_)), Ok(Some(arg))) = (lines.next_line().await, lines.next_line().await)
                        else {
                            return;
                        };
                        args.push(arg.to_ascii_uppercase());
                    }
                    let command = args.first().cloned().unwrap_or_default();
                    let replica = connection < replicas;
                    let reply: &[u8] = match command.as_str() {
                        "ROLE" if role_denied => {
                            b"-NOPERM User default has no permissions to run the 'role' command\r\n"
                        }
                        "ROLE" if replica => b"*1\r\n$5\r\nslave\r\n",
                        "ROLE" => b"*1\r\n$6\r\nmaster\r\n",
                        "GET" | "PSETEX" if replica => {
                            b"-READONLY You can't write against a read only replica.\r\n"
                        }
                        "GET" => b"$-1\r\n",
                        _ => b"+OK\r\n",
                    };
                    if write.write_all(reply).await.is_err() {
                        return;
                    }
                }
            });
        }
    }

    async fn cache_behind_replicas(replicas: usize, role_denied: bool) -> Cache {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve_replicas_then_primary(listener, replicas, role_denied));
        let config = Config {
            store_type: "redis-server".into(),
            config: Some(serde_yaml::from_str(&format!("address: redis://{addr}")).unwrap()),
        };
        Cache::new(&config).unwrap()
    }

    #[tokio::test]
    async fn redis_server_reconnects_after_a_read_only_reply() {
        let cache = cache_behind_replicas(1, false).await;
        let (value, existed) = cache.get_or_set("k", "a", Duration::from_secs(60)).await.unwrap();
        assert_eq!((value.as_str(), existed), ("a", false));
    }

    #[tokio::test]
    async fn redis_server_keeps_dialling_until_it_reaches_the_primary() {
        let cache = cache_behind_replicas(6, false).await;
        let (value, existed) = cache.get_or_set("k", "a", Duration::from_secs(60)).await.unwrap();
        assert_eq!((value.as_str(), existed), ("a", false));
    }

    #[tokio::test]
    async fn redis_server_keeps_the_newest_connection_when_role_is_denied() {
        let cache = cache_behind_replicas(1, true).await;
        let (value, existed) = cache.get_or_set("k", "a", Duration::from_secs(60)).await.unwrap();
        assert_eq!((value.as_str(), existed), ("a", false));
    }
}
