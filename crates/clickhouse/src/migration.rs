//! Applies the embedded xatu `ClickHouse` schema (`deploy/migrations/clickhouse/xatu`),
//! keeping its state in the same table and format as the `migrate` CLI's `ClickHouse`
//! driver, so that CLI can read and continue it.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};

use crate::{Client, config::TlsConfig, dsn};

const SET: &str = "xatu";
const MIGRATIONS_TABLE: &str = "schema_migrations_xatu";
static FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/migrations.rs"));

struct Migration {
    version: u64,
    up: &'static str,
}

fn migrations() -> Result<Vec<Migration>> {
    let mut out: Vec<Migration> = Vec::new();
    for (name, body) in FILES {
        let Some((version, rest)) = name.split_once('_') else {
            continue;
        };
        if !rest.ends_with(".up.sql") {
            continue;
        }
        let version: u64 = version
            .parse()
            .map_err(|e| anyhow!("reading embedded {SET} migrations: {name}: {e}"))?;
        if out.iter().any(|m| m.version == version) {
            bail!("reading embedded {SET} migrations: duplicate migration file: {name}");
        }
        out.push(Migration { version, up: body });
    }
    out.sort_by_key(|m| m.version);
    Ok(out)
}

/// Parses `dsn`, accepting only the native protocol schemes.
fn parse(dsn: &str, tls: &TlsConfig) -> Result<dsn::Endpoint> {
    let endpoint = dsn::parse(dsn, tls).map_err(|e| anyhow!("parsing clickhouse dsn: {e}"))?;
    if endpoint.protocol != dsn::Protocol::Native {
        let scheme = dsn.split_once("://").map_or("", |(s, _)| s);
        bail!("unsupported clickhouse dsn scheme {scheme:?}, migrations need the native protocol");
    }
    Ok(endpoint)
}

fn quote_backticks(name: &str) -> String {
    format!("`{}`", name.replace('`', "\\`"))
}

/// Creates the database named in `dsn` on the `'{cluster}'` cluster if it is
/// missing, then applies the embedded xatu migration set to it. `dsn` uses the
/// `ClickHouse` writer format, such as `clickhouse://user:pass@host:9000/mainnet`.
/// Migration state is kept in `schema_migrations_xatu`, the same table the
/// `migrate` CLI uses for this set.
pub async fn up(dsn: &str) -> Result<()> {
    up_with_tls(dsn, &TlsConfig::default()).await
}

/// [`up`] with the writer's `tls` settings.
pub async fn up_with_tls(dsn: &str, tls: &TlsConfig) -> Result<()> {
    let endpoint = parse(dsn, tls)?;
    let database = endpoint.database.clone();
    let client = Client::new(&endpoint, tls).map_err(|e| anyhow!("connecting to clickhouse: {e}"))?;

    client
        .with_database("default")
        .execute(&format!(
            "CREATE DATABASE IF NOT EXISTS {} ON CLUSTER '{{cluster}}'",
            quote_backticks(&database)
        ))
        .await
        .map_err(|e| anyhow!("creating clickhouse database {database:?}: {e}"))?;

    let migrations = migrations()?;
    ensure_version_table(&client, &database)
        .await
        .map_err(|e| anyhow!("connecting to clickhouse database {database:?}: {e}"))?;
    apply(&client, &migrations)
        .await
        .map_err(|e| anyhow!("applying {SET} migrations to {database:?}: {e}"))?;
    let version = current_state(&client)
        .await
        .map_err(|e| anyhow!("reading migration version of {database:?}: {e}"))?
        .map_or(0, |s| s.version);

    tracing::info!(database = %database, set = SET, version, "ClickHouse migrations applied");
    Ok(())
}

async fn ensure_version_table(client: &Client, database: &str) -> Result<()> {
    let existing: Option<String> = client
        .fetch_optional(&format!(
            "SHOW TABLES FROM \"{}\" LIKE '{MIGRATIONS_TABLE}'",
            database.replace('"', "\"\"")
        ))
        .await?;
    if existing.is_some() {
        return Ok(());
    }
    client
        .execute(&format!(
            "CREATE TABLE {MIGRATIONS_TABLE} (version Int64, dirty UInt8, sequence UInt64) Engine=TinyLog"
        ))
        .await?;
    Ok(())
}

struct State {
    version: u64,
    dirty: bool,
    sequence: u64,
}

async fn current_state(client: &Client) -> Result<Option<State>> {
    let row: Option<(i64, u8, u64)> = client
        .fetch_optional(&format!(
            "SELECT version, dirty, sequence FROM `{MIGRATIONS_TABLE}` ORDER BY sequence DESC LIMIT 1"
        ))
        .await?;
    Ok(row.map(|(v, dirty, sequence)| State {
        version: u64::try_from(v).unwrap_or(0),
        dirty: dirty == 1,
        sequence,
    }))
}

async fn set_version(client: &Client, version: u64, dirty: bool, last_sequence: &mut u64) -> Result<()> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    let sequence = now.max(last_sequence.saturating_add(1));
    *last_sequence = sequence;
    client
        .execute(&format!(
            "INSERT INTO {MIGRATIONS_TABLE} (version, dirty, sequence) VALUES ({version}, {}, {sequence})",
            u8::from(dirty)
        ))
        .await?;
    Ok(())
}

async fn apply(client: &Client, migrations: &[Migration]) -> Result<()> {
    let state = current_state(client).await?;
    if let Some(State {
        version, dirty: true, ..
    }) = state
    {
        bail!("Dirty database version {version}. Fix and force version.");
    }
    let mut last_sequence = state.as_ref().map_or(0, |s| s.sequence);
    let current = state.map(|s| s.version);
    if let Some(v) = current
        && !migrations.iter().any(|m| m.version == v)
    {
        bail!("no migration found for version {v}");
    }
    for m in migrations
        .iter()
        .filter(|m| current.is_none_or(|v| m.version > v))
    {
        set_version(client, m.version, true, &mut last_sequence).await?;
        for statement in m.up.split_inclusive(';') {
            if statement.trim().is_empty() {
                continue;
            }
            client
                .execute(statement)
                .await
                .map_err(|e| anyhow!("migration failed in line 0: {statement} (details: {e})"))?;
        }
        set_version(client, m.version, false, &mut last_sequence).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embeds_every_up_migration_in_order() {
        let versions: Vec<u64> = migrations().unwrap().iter().map(|m| m.version).collect();
        assert_eq!(versions.first(), Some(&1));
        assert!(versions.contains(&37));
        assert!(versions.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn rejects_dsns_without_the_native_protocol() {
        let tls = TlsConfig::default();
        assert_eq!(
            parse("http://localhost:8123/db", &tls).err().unwrap().to_string(),
            "unsupported clickhouse dsn scheme \"http\", migrations need the native protocol"
        );
        assert!(parse("HTTPS://localhost/db", &tls).is_err());
        assert!(parse("ClickHouse://localhost:9000/db", &tls).is_ok());
        let e = parse("default:pw@localhost:9000/mainnet", &tls).unwrap();
        assert_eq!(
            (e.address(), e.database.as_str()),
            ("localhost:9000".into(), "mainnet")
        );
    }
}
