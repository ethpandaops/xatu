use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Result, bail};
use prometheus::CounterVec;
use redis::{
    AsyncCommands, RedisResult,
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

enum Redis {
    Server(ConnectionManager),
    Cluster(Box<Cluster>),
}

impl Redis {
    async fn get(&self, key: &str) -> RedisResult<Option<String>> {
        match self {
            Self::Server(c) => c.clone().get(key).await,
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
            Self::Server(c) => c.clone().pset_ex(key, value, ms).await,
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
        bail!("invalid redis cluster address: {address}");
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
                let conn = ConnectionManager::new_lazy_with_config(client, ConnectionManagerConfig::new())?;
                Ok(Self {
                    cache_type: "redis-server",
                    backend: Backend::Redis {
                        prefix: c.prefix,
                        conn: Redis::Server(conn),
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
}
