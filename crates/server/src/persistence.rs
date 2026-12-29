use std::{collections::HashSet, net::IpAddr, str::FromStr, time::SystemTime};

use anyhow::{Result, anyhow, bail};
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use openssl::ssl::{SslConnector, SslMethod, SslVerifyMode};
use postgres_openssl::MakeTlsConnector;
use serde::{Deserialize, Serialize};
use tokio_postgres::{config::SslMode, types::ToSql};
use xatu_proto::xatu::ConsensusNodeStatus;

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub enabled: bool,
    pub connection_string: String,
    pub driver_name: String,
    pub max_idle_conns: i64,
    pub max_open_conns: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: false,
            connection_string: String::new(),
            driver_name: String::new(),
            max_idle_conns: 2,
            max_open_conns: 0,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.enabled && self.connection_string.is_empty() {
            bail!("connectionString is required");
        }
        Ok(())
    }
}

/// A row of the `node_record` table as written by the coordinator.
#[derive(Debug, Clone, Default)]
pub struct NodeRecord {
    pub enr: String,
    pub signature: Option<Vec<u8>>,
    pub seq: Option<i64>,
    pub id: Option<String>,
    pub secp256k1: Option<Vec<u8>>,
    pub ip4: Option<IpAddr>,
    pub ip6: Option<IpAddr>,
    pub geo_city: Option<String>,
    pub geo_country: Option<String>,
    pub geo_country_code: Option<String>,
    pub geo_continent_code: Option<String>,
    pub geo_longitude: Option<f64>,
    pub geo_latitude: Option<f64>,
    pub geo_autonomous_system_number: Option<i32>,
    pub geo_autonomous_system_organization: Option<String>,
    pub tcp4: Option<i32>,
    pub tcp6: Option<i32>,
    pub udp4: Option<i32>,
    pub udp6: Option<i32>,
    pub eth2: Option<Vec<u8>>,
    pub attnets: Option<Vec<u8>>,
    pub syncnets: Option<Vec<u8>>,
    pub node_id: Option<String>,
    pub peer_id: Option<String>,
    pub cgc: Option<Vec<u8>>,
    pub next_fork_digest: Option<Vec<u8>>,
}

impl NodeRecord {
    pub fn from_enr(p: crate::enr::ParsedEnr) -> Self {
        let port = |v: Option<u32>| v.map(|p| p as i32);
        Self {
            enr: p.enr,
            signature: Some(p.signature),
            seq: Some(p.seq as i64),
            id: p.id,
            secp256k1: p.secp256k1,
            ip4: p.ip4.and_then(|s| s.parse().ok()),
            ip6: p.ip6.and_then(|s| s.parse().ok()),
            tcp4: port(p.tcp4),
            tcp6: port(p.tcp6),
            udp4: port(p.udp4),
            udp6: port(p.udp6),
            eth2: p.eth2,
            attnets: p.attnets,
            syncnets: p.syncnets,
            node_id: Some(p.node_id),
            peer_id: p.peer_id,
            cgc: p.cgc,
            next_fork_digest: p.nfd,
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ExecutionStatus {
    pub enr: String,
    pub name: String,
    pub capabilities: String,
    pub protocol_version: String,
    pub network_id: String,
    pub total_difficulty: String,
    pub head: Vec<u8>,
    pub genesis: Vec<u8>,
    pub fork_id_hash: Vec<u8>,
    pub fork_id_next: String,
}

#[derive(Debug, Clone)]
pub struct Activity {
    pub enr: String,
    pub client_id: String,
    pub connected: bool,
}

type Param = Box<dyn ToSql + Sync + Send>;

fn bytes(v: &[u8]) -> Option<Vec<u8>> {
    (!v.is_empty()).then(|| v.to_vec())
}

fn refs(params: &[Param]) -> Vec<&(dyn ToSql + Sync)> {
    params.iter().map(|p| p.as_ref() as &(dyn ToSql + Sync)).collect()
}

fn any<T: ToSql + Sync + Send + 'static>(
    params: &mut Vec<Param>,
    column: &str,
    values: Vec<T>,
) -> Option<String> {
    if values.is_empty() {
        return None;
    }
    params.push(Box::new(values));
    Some(format!("{column} = ANY(${})", params.len()))
}

fn network_id_strings(ids: &[u64]) -> Vec<String> {
    ids.iter().map(u64::to_string).collect()
}

fn placeholders(start: usize, n: usize) -> String {
    (start..start + n)
        .map(|i| format!("${i}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// PostgreSQL persistence over the tables in `migrations/postgres`. The
/// connection string's `sslmode` (`disable`, `prefer`, the default, or
/// `require`) decides whether connections use TLS. Like `sslmode=require` in
/// libpq, TLS does not verify the server certificate.
///
/// As in libpq, a setting the connection string leaves out is read from its
/// environment variable: `PGHOST`, `PGPORT`, `PGDATABASE`, `PGUSER`,
/// `PGPASSWORD` (also when the password is empty), and `PGSSLMODE` while
/// `sslmode` is unset or `prefer`.
pub struct Client {
    pool: Pool,
}

const NODE_RECORD_COLUMNS: &str = "enr, signature, seq, consecutive_dial_attempts, id, secp256k1, ip4, ip6, geo_city, geo_country, geo_country_code, geo_continent_code, geo_longitude, geo_latitude, geo_autonomous_system_number, geo_autonomous_system_organization, tcp4, tcp6, udp4, udp6, eth2, attnets, syncnets, node_id, peer_id, cgc, next_fork_digest";

const ROWS_PER_STATEMENT: usize = 1000;

const CANDIDATES_PER_EXECUTION_RECORD: i64 = 20;

const CONSENSUS_COLUMNS: &str = "consensus_id, enr, node_id, peer_id, create_time, name, fork_digest, next_fork_digest, finalized_root, finalized_epoch, head_root, head_slot, cgc, network_id";

fn db_error(e: tokio_postgres::Error) -> anyhow::Error {
    match e.as_db_error() {
        Some(db) => anyhow!(
            "{}: {} (SQLSTATE {})",
            db.severity(),
            db.message(),
            db.code().code()
        ),
        None => e.into(),
    }
}

fn apply_libpq_env(pg: &mut tokio_postgres::Config) -> Result<()> {
    let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    if pg.get_hosts().is_empty()
        && pg.get_hostaddrs().is_empty()
        && let Some(hosts) = var("PGHOST")
    {
        for host in hosts.split(',') {
            pg.host(host);
        }
    }
    if pg.get_ports().is_empty()
        && let Some(ports) = var("PGPORT")
    {
        for port in ports.split(',') {
            pg.port(if port.is_empty() {
                5432
            } else {
                port.parse().map_err(|_| anyhow!("invalid PGPORT \"{ports}\""))?
            });
        }
    }
    if pg.get_dbname().is_none()
        && let Some(dbname) = var("PGDATABASE")
    {
        pg.dbname(dbname);
    }
    if pg.get_user().is_none()
        && let Some(user) = var("PGUSER")
    {
        pg.user(user);
    }
    if pg.get_password().is_none_or(<[u8]>::is_empty)
        && let Some(password) = var("PGPASSWORD")
    {
        pg.password(password);
    }
    if pg.get_ssl_mode() == SslMode::Prefer
        && let Some(mode) = var("PGSSLMODE")
    {
        pg.ssl_mode(match mode.as_str() {
            "disable" => SslMode::Disable,
            "prefer" => SslMode::Prefer,
            "require" => SslMode::Require,
            _ => bail!("invalid PGSSLMODE \"{mode}\""),
        });
    }
    Ok(())
}

impl Client {
    pub fn new(config: &Config) -> Result<Self> {
        if config.driver_name != "postgres" {
            bail!(
                "unsupported persistence driverName \"{}\", only \"postgres\" is supported",
                config.driver_name
            );
        }
        let mut pg = tokio_postgres::Config::from_str(&config.connection_string)
            .map_err(|e| anyhow!("invalid connectionString: {e}"))?;
        apply_libpq_env(&mut pg)?;
        let mut tls = SslConnector::builder(SslMethod::tls())?;
        tls.set_verify(SslVerifyMode::NONE);
        let mgr = Manager::from_config(
            pg,
            MakeTlsConnector::new(tls.build()),
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let max = if config.max_open_conns > 0 {
            config.max_open_conns as usize
        } else {
            64
        };
        let pool = Pool::builder(mgr).max_size(max).build()?;
        Ok(Self { pool })
    }

    async fn exec(&self, sql: &str, params: &[Param]) -> Result<u64> {
        let conn = self.pool.get().await?;
        conn.execute(sql, &refs(params)).await.map_err(db_error)
    }

    async fn query_strings(&self, sql: &str, params: &[Param]) -> Result<Vec<String>> {
        let conn = self.pool.get().await?;
        let rows = conn.query(sql, &refs(params)).await.map_err(db_error)?;
        rows.iter().map(|r| Ok(r.try_get::<_, String>(0)?)).collect()
    }

    pub async fn insert_node_records(&self, records: &[NodeRecord]) -> Result<()> {
        for batch in records.chunks(ROWS_PER_STATEMENT) {
            let mut params: Vec<Param> = Vec::with_capacity(batch.len() * 27);
            let mut rows = Vec::with_capacity(batch.len());
            for r in batch {
                let start = params.len() + 1;
                params.push(Box::new(r.enr.clone()));
                params.push(Box::new(r.signature.clone()));
                params.push(Box::new(r.seq));
                params.push(Box::new(0_i32));
                params.push(Box::new(r.id.clone()));
                params.push(Box::new(r.secp256k1.clone()));
                params.push(Box::new(r.ip4));
                params.push(Box::new(r.ip6));
                params.push(Box::new(r.geo_city.clone()));
                params.push(Box::new(r.geo_country.clone()));
                params.push(Box::new(r.geo_country_code.clone()));
                params.push(Box::new(r.geo_continent_code.clone()));
                params.push(Box::new(r.geo_longitude));
                params.push(Box::new(r.geo_latitude));
                params.push(Box::new(r.geo_autonomous_system_number));
                params.push(Box::new(r.geo_autonomous_system_organization.clone()));
                params.push(Box::new(r.tcp4));
                params.push(Box::new(r.tcp6));
                params.push(Box::new(r.udp4));
                params.push(Box::new(r.udp6));
                params.push(Box::new(r.eth2.clone()));
                params.push(Box::new(r.attnets.clone()));
                params.push(Box::new(r.syncnets.clone()));
                params.push(Box::new(r.node_id.clone()));
                params.push(Box::new(r.peer_id.clone()));
                params.push(Box::new(r.cgc.clone()));
                params.push(Box::new(r.next_fork_digest.clone()));
                rows.push(format!("({})", placeholders(start, params.len() + 1 - start)));
            }
            let sql = format!(
                "INSERT INTO node_record ({NODE_RECORD_COLUMNS}) VALUES {} ON CONFLICT (enr) DO NOTHING",
                rows.join(", ")
            );
            self.exec(&sql, &params).await?;
        }
        Ok(())
    }

    /// Marks a node record as connected; `cgc` is only written when given.
    pub async fn update_node_record_connected(&self, enr: &str, cgc: Option<Option<Vec<u8>>>) -> Result<()> {
        let mut params: Vec<Param> = vec![Box::new(enr.to_string()), Box::new(SystemTime::now())];
        let mut sql =
            "UPDATE node_record SET enr = $1, last_connect_time = $2, consecutive_dial_attempts = 0"
                .to_string();
        if let Some(cgc) = cgc {
            params.push(Box::new(cgc));
            sql.push_str(", cgc = $3");
        }
        sql.push_str(" WHERE enr = $1");
        self.exec(&sql, &params).await?;
        Ok(())
    }

    pub async fn checkout_stalled_node_records(&self, consensus: bool, limit: i64) -> Result<Vec<String>> {
        let eth2 = if consensus {
            "eth2 IS NOT NULL"
        } else {
            "eth2 IS NULL"
        };
        let sql = format!(
            "WITH stalled AS (SELECT enr FROM node_record WHERE {eth2} AND consecutive_dial_attempts < 1000 \
             AND (last_dial_time < now() - interval '1 minute' OR last_dial_time IS NULL) \
             AND (last_connect_time < now() - interval '1 day' OR last_connect_time IS NULL) \
             ORDER BY last_dial_time DESC LIMIT $1 FOR UPDATE SKIP LOCKED) \
             UPDATE node_record SET consecutive_dial_attempts = consecutive_dial_attempts + 1, last_dial_time = now() \
             FROM stalled WHERE node_record.enr = stalled.enr RETURNING node_record.enr"
        );
        self.query_strings(&sql, &[Box::new(limit)]).await
    }

    /// A status for a record that is not in `node_record`, such as a client's own seed peer, is
    /// skipped.
    pub async fn insert_node_record_execution(&self, s: &ExecutionStatus) -> Result<()> {
        let params: Vec<Param> = vec![
            Box::new(s.enr.clone()),
            Box::new(SystemTime::now()),
            Box::new(s.name.clone()),
            Box::new(s.capabilities.clone()),
            Box::new(s.protocol_version.clone()),
            Box::new(s.network_id.clone()),
            Box::new(s.total_difficulty.clone()),
            Box::new(bytes(&s.head)),
            Box::new(bytes(&s.genesis)),
            Box::new(bytes(&s.fork_id_hash)),
            Box::new(s.fork_id_next.clone()),
        ];
        self.exec(
            "INSERT INTO node_record_execution (enr, create_time, name, capabilities, protocol_version, network_id, total_difficulty, head, genesis, fork_id_hash, fork_id_next) \
             SELECT nr.enr, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11 FROM node_record AS nr WHERE nr.enr = $1",
            &params,
        )
        .await
        .inspect_err(|e| tracing::error!(error = %e, "failed to insert node record execution"))?;
        Ok(())
    }

    async fn list_recent_enrs(
        &self,
        table: &str,
        bytes_column: &str,
        network_ids: &[u64],
        hashes: &[Vec<u8>],
        limit: i64,
    ) -> Result<Vec<String>> {
        let mut params: Vec<Param> = Vec::new();
        let mut conds = Vec::new();
        conds.extend(any(&mut params, "network_id", network_id_strings(network_ids)));
        conds.extend(any(&mut params, bytes_column, hashes.to_vec()));
        params.push(Box::new(limit));
        let filter = if conds.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conds.join(" AND "))
        };
        let sql = format!(
            "SELECT enr FROM {table}{filter} ORDER BY create_time DESC LIMIT ${}",
            params.len()
        );
        self.query_strings(&sql, &params).await
    }

    pub async fn list_node_record_executions(
        &self,
        network_ids: &[u64],
        fork_id_hashes: &[Vec<u8>],
    ) -> Result<Vec<String>> {
        self.list_recent_enrs(
            "node_record_execution",
            "fork_id_hash",
            network_ids,
            fork_id_hashes,
            100,
        )
        .await
    }

    pub async fn list_node_record_consensus(
        &self,
        network_ids: &[u64],
        fork_digests: &[Vec<u8>],
    ) -> Result<Vec<String>> {
        self.list_recent_enrs(
            "node_record_consensus",
            "fork_digest",
            network_ids,
            fork_digests,
            100,
        )
        .await
    }

    pub async fn insert_node_record_consensus(&self, records: &[ConsensusNodeStatus]) -> Result<()> {
        let now = SystemTime::now();
        for (i, batch) in records.chunks(500).enumerate() {
            let mut params: Vec<Param> = Vec::with_capacity(batch.len() * 13);
            let mut rows = Vec::with_capacity(batch.len());
            for r in batch {
                let start = params.len() + 1;
                params.push(Box::new(r.node_record.clone()));
                params.push(Box::new(r.node_id.clone()));
                params.push(Box::new(r.peer_id.clone()));
                params.push(Box::new(now));
                params.push(Box::new(r.name.clone()));
                params.push(Box::new(bytes(&r.fork_digest)));
                params.push(Box::new(bytes(&r.next_fork_digest)));
                params.push(Box::new(bytes(&r.finalized_root)));
                params.push(Box::new(bytes(&r.finalized_epoch)));
                params.push(Box::new(bytes(&r.head_root)));
                params.push(Box::new(bytes(&r.head_slot)));
                params.push(Box::new(bytes(&r.cgc)));
                params.push(Box::new(r.network_id.to_string()));
                rows.push(format!("(DEFAULT, {})", placeholders(start, 13)));
            }
            let sql = format!(
                "INSERT INTO node_record_consensus ({CONSENSUS_COLUMNS}) VALUES {}",
                rows.join(", ")
            );
            self.exec(&sql, &params).await.inspect_err(|e| {
                tracing::error!(
                    error = %e,
                    "failed to bulk insert node record consensus batch {}-{}",
                    i * 500,
                    i * 500 + batch.len() - 1
                );
            })?;
        }
        Ok(())
    }

    /// Of the activities with the same ENR and client, the last one wins. An activity for a record
    /// that is not in `node_record`, such as a client's own seed peer, is skipped.
    pub async fn upsert_node_record_activities(&self, activities: &[Activity]) -> Result<()> {
        let mut seen = HashSet::new();
        let latest: Vec<&Activity> = activities
            .iter()
            .rev()
            .filter(|a| seen.insert((a.enr.as_str(), a.client_id.as_str())))
            .collect();
        let params: Vec<Param> = vec![
            Box::new(latest.iter().map(|a| a.enr.clone()).collect::<Vec<_>>()),
            Box::new(latest.iter().map(|a| a.client_id.clone()).collect::<Vec<_>>()),
            Box::new(latest.iter().map(|a| a.connected).collect::<Vec<_>>()),
            Box::new(SystemTime::now()),
        ];
        self.exec(
            "INSERT INTO node_record_activity (enr, client_id, create_time, update_time, connected) \
             SELECT a.enr, a.client_id, $4, $4, a.connected \
             FROM unnest($1::text[], $2::text[], $3::bool[]) AS a (enr, client_id, connected) \
             JOIN node_record AS nr ON nr.enr = a.enr \
             ON CONFLICT ON CONSTRAINT c_unique DO UPDATE SET update_time = EXCLUDED.update_time, connected = EXCLUDED.connected",
            &params,
        )
        .await?;
        Ok(())
    }

    /// Returns up to `limit` execution node records, most recent Status first,
    /// with at most one record per node and none for a node that a record in
    /// `ignored` already belongs to.
    pub async fn list_available_execution_node_records(
        &self,
        client_id: &str,
        ignored: &[String],
        network_ids: &[u64],
        fork_id_hashes: &[Vec<u8>],
        capabilities: &[String],
        limit: i64,
    ) -> Result<Vec<String>> {
        let mut params: Vec<Param> = vec![Box::new(client_id.to_string())];
        params.push(Box::new(ignored.to_vec()));
        let mut conds = vec![
            "nre.create_time > now() - interval '1 week'".to_string(),
            "(nra.active_clients < 2 OR nra.active_clients IS NULL)".to_string(),
            "nre.enr NOT IN (SELECT enr FROM node_record_activity \
               WHERE client_id = $1 AND NOT connected AND update_time > now() - interval '30 minutes')"
                .to_string(),
            "NOT (nre.enr = ANY($2))".to_string(),
        ];
        conds.extend(any(
            &mut params,
            "nre.network_id",
            network_id_strings(network_ids),
        ));
        conds.extend(any(&mut params, "nre.fork_id_hash", fork_id_hashes.to_vec()));
        for cap in capabilities {
            params.push(Box::new(format!("%{cap}%")));
            conds.push(format!("nre.capabilities LIKE ${}", params.len()));
        }
        let page = limit.saturating_mul(CANDIDATES_PER_EXECUTION_RECORD);
        params.push(Box::new(page));
        params.push(Box::new(0_i64));
        let offset = params.len();
        let sql = format!(
            "SELECT nre.enr FROM node_record_execution AS nre \
             LEFT JOIN (SELECT enr, COUNT(*) AS active_clients \
               FROM node_record_activity WHERE update_time > now() - interval '1 hour' AND client_id <> $1 GROUP BY enr) AS nra \
             ON nra.enr = nre.enr WHERE {} GROUP BY nre.enr ORDER BY max(nre.create_time) DESC, nre.enr LIMIT ${} OFFSET ${offset}",
            conds.join(" AND "),
            offset - 1,
        );
        let node =
            |record: &String| crate::enr::node_key(record).unwrap_or_else(|| record.clone().into_bytes());
        let mut held: HashSet<Vec<u8>> = ignored.iter().map(node).collect();
        let wanted = usize::try_from(limit).unwrap_or_default();
        let mut available = Vec::new();
        let mut skip = 0_i64;
        while available.len() < wanted {
            params[offset - 1] = Box::new(skip);
            let candidates = self.query_strings(&sql, &params).await?;
            let fetched = candidates.len();
            available.extend(
                candidates
                    .into_iter()
                    .filter(|record| held.insert(node(record)))
                    .take(wanted - available.len()),
            );
            if i64::try_from(fetched).unwrap_or(i64::MAX) < page {
                break;
            }
            skip = skip.saturating_add(page);
        }
        Ok(available)
    }

    pub async fn list_available_consensus_node_records(
        &self,
        ignored: &[String],
        network_ids: &[u64],
        limit: i64,
    ) -> Result<Vec<String>> {
        let mut params: Vec<Param> = Vec::new();
        let mut conds = vec![
            "nrc.create_time > now() - interval '1 week'".to_string(),
            "(nra.active_clients < 2 OR nra.active_clients IS NULL)".to_string(),
        ];
        conds.extend(any(&mut params, "nrc.enr", ignored.to_vec()).map(|c| format!("NOT ({c})")));
        conds.extend(any(
            &mut params,
            "nrc.network_id",
            network_id_strings(network_ids),
        ));
        params.push(Box::new(limit));
        let sql = format!(
            "SELECT nrc.enr, COALESCE(nra.active_clients, 0) AS active_clients, \
               COALESCE(nra.last_connect_time, nr.last_connect_time) AS last_connect_time \
             FROM node_record_consensus AS nrc JOIN node_record AS nr ON nr.enr = nrc.enr \
             LEFT JOIN (SELECT nra.enr, COUNT(DISTINCT client_id) AS active_clients, MAX(nr.last_connect_time) AS last_connect_time \
               FROM node_record_activity AS nra JOIN node_record AS nr ON nra.enr = nr.enr \
               WHERE nra.update_time > now() - interval '12 hours' GROUP BY nra.enr) AS nra ON nra.enr = nrc.enr \
             WHERE {} GROUP BY nrc.enr, nra.active_clients, nra.last_connect_time, nr.last_connect_time \
             ORDER BY COALESCE(nra.last_connect_time, nr.last_connect_time) ASC LIMIT ${}",
            conds.join(" AND "),
            params.len()
        );
        self.query_strings(&sql, &params).await
    }

    async fn single_value(&self, sql: &str, params: &[Param]) -> Result<Option<String>> {
        let conn = self.pool.get().await?;
        let rows = conn.query(sql, &refs(params)).await.map_err(db_error)?;
        if rows.len() != 1 {
            return Ok(None);
        }
        let v: Option<String> = rows[0].try_get(0)?;
        v.map(Some)
            .ok_or_else(|| anyhow!("db scan failed: value is NULL"))
    }

    /// The stored value and when it was last written.
    pub async fn get_cannon_location(
        &self,
        network_id: &str,
        typ: &str,
    ) -> Result<Option<(String, SystemTime)>> {
        let conn = self.pool.get().await?;
        let row = conn
            .query_opt(
                "SELECT value, update_time FROM cannon_location WHERE network_id = $1 AND type = $2",
                &[&network_id, &typ],
            )
            .await
            .map_err(db_error)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let value: Option<String> = row.try_get(0)?;
        let value = value.ok_or_else(|| anyhow!("db scan failed: value is NULL"))?;
        Ok(Some((value, row.try_get(1)?)))
    }

    pub async fn upsert_cannon_location(&self, network_id: &str, typ: &str, value: &str) -> Result<()> {
        let now = SystemTime::now();
        let sql = "INSERT INTO cannon_location (location_id, create_time, update_time, network_id, type, value) VALUES (DEFAULT, $1, $2, $3, $4, $5) \
             ON CONFLICT ON CONSTRAINT cannon_location_unique DO UPDATE SET update_time = EXCLUDED.update_time, value = EXCLUDED.value";
        tracing::debug!(sql, args = ?(now, now, network_id, typ, value), "UpsertCannonLocation");
        self.exec(
            sql,
            &[
                Box::new(now),
                Box::new(now),
                Box::new(network_id.to_string()),
                Box::new(typ.to_string()),
                Box::new(value.to_string()),
            ],
        )
        .await?;
        Ok(())
    }

    pub async fn get_relay_monitor_location(
        &self,
        network: &str,
        client: &str,
        typ: &str,
        relay: &str,
    ) -> Result<Option<String>> {
        self.single_value(
            "SELECT value FROM relay_monitor_location WHERE meta_network_name = $1 AND meta_client_name = $2 AND type = $3 AND relay_name = $4",
            &[
                Box::new(network.to_string()),
                Box::new(client.to_string()),
                Box::new(typ.to_string()),
                Box::new(relay.to_string()),
            ],
        )
        .await
    }

    pub async fn upsert_relay_monitor_location(
        &self,
        network: &str,
        client: &str,
        typ: &str,
        relay: &str,
        value: &str,
    ) -> Result<()> {
        let now = SystemTime::now();
        let sql = "INSERT INTO relay_monitor_location (location_id, create_time, update_time, meta_network_name, meta_client_name, type, relay_name, value) \
             VALUES (DEFAULT, $1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT ON CONSTRAINT relay_monitor_location_unique DO UPDATE SET update_time = EXCLUDED.update_time, value = EXCLUDED.value";
        tracing::debug!(sql, args = ?(now, now, network, client, typ, relay, value), "UpsertRelayMonitorLocation");
        self.exec(
            sql,
            &[
                Box::new(now),
                Box::new(now),
                Box::new(network.to_string()),
                Box::new(client.to_string()),
                Box::new(typ.to_string()),
                Box::new(relay.to_string()),
                Box::new(value.to_string()),
            ],
        )
        .await?;
        Ok(())
    }
}
