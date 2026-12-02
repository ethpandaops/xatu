//! Applies the embedded xatu `ClickHouse` schema (`deploy/migrations/clickhouse/xatu`),
//! keeping its state in the same table and format as golang-migrate's `ClickHouse`
//! driver, so either implementation can continue from the other.

use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, anyhow, bail};
use clickhouse::Client;

use crate::{config::TlsConfig, dsn};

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

/// Parses `dsn` the way Go's `migration.parseDSN` validates it: only the native
/// protocol schemes are accepted.
fn parse(dsn: &str) -> Result<dsn::Endpoint> {
    let scheme = dsn.split_once("://").map_or("clickhouse", |(s, _)| s);
    if !matches!(scheme, "clickhouse" | "tcp" | "clickhouses") {
        bail!("unsupported clickhouse dsn scheme {scheme:?}, migrations need the native protocol");
    }
    dsn::parse(dsn, &TlsConfig::default()).map_err(|e| anyhow!("parsing clickhouse dsn: {e}"))
}

fn quote_backticks(name: &str) -> String {
    format!("`{}`", name.replace('`', "\\`"))
}

/// The `clickhouse` crate reads `?` as a bind placeholder; `??` is a literal `?`.
fn literal(sql: &str) -> String {
    sql.replace('?', "??")
}

/// Creates the database named in `dsn` on the `'{cluster}'` cluster if it is
/// missing, then applies the embedded xatu migration set to it. `dsn` uses the
/// `ClickHouse` writer format, such as `clickhouse://user:pass@host:9000/mainnet`.
/// Migration state is kept in `schema_migrations_xatu`, the same table the
/// golang-migrate CLI uses for this set.
pub async fn up(dsn: &str) -> Result<()> {
    let endpoint = parse(dsn)?;
    let database = endpoint.database.clone();
    let client = endpoint
        .client(&TlsConfig::default())
        .map_err(|e| anyhow!("connecting to clickhouse: {e}"))?;

    client
        .clone()
        .with_database("default")
        .query(&literal(&format!(
            "CREATE DATABASE IF NOT EXISTS {} ON CLUSTER '{{cluster}}'",
            quote_backticks(&database)
        )))
        .execute()
        .await
        .map_err(|e| anyhow!("creating clickhouse database {database:?}: {e}"))?;

    let migrations = migrations()?;
    ensure_version_table(&client, &database)
        .await
        .map_err(|e| anyhow!("connecting to clickhouse database {database:?}: {e}"))?;
    apply(&client, &migrations)
        .await
        .map_err(|e| anyhow!("applying {SET} migrations to {database:?}: {e}"))?;
    let version = current_version(&client)
        .await
        .map_err(|e| anyhow!("reading migration version of {database:?}: {e}"))?
        .map_or(0, |(v, _)| v);

    tracing::info!(database = %database, set = SET, version, "ClickHouse migrations applied");
    Ok(())
}

async fn ensure_version_table(client: &Client, database: &str) -> Result<()> {
    let existing: Option<String> = client
        .query(&literal(&format!(
            "SHOW TABLES FROM \"{}\" LIKE '{MIGRATIONS_TABLE}'",
            database.replace('"', "\"\"")
        )))
        .fetch_optional()
        .await?;
    if existing.is_some() {
        return Ok(());
    }
    client
        .query(&format!(
            "CREATE TABLE {MIGRATIONS_TABLE} (version Int64, dirty UInt8, sequence UInt64) Engine=TinyLog"
        ))
        .execute()
        .await?;
    Ok(())
}

async fn current_version(client: &Client) -> Result<Option<(u64, bool)>> {
    let row: Option<(i64, u8)> = client
        .query(&format!(
            "SELECT version, dirty FROM `{MIGRATIONS_TABLE}` ORDER BY sequence DESC LIMIT 1"
        ))
        .fetch_optional()
        .await?;
    Ok(row.map(|(v, dirty)| (u64::try_from(v).unwrap_or(0), dirty == 1)))
}

async fn set_version(client: &Client, version: u64, dirty: bool) -> Result<()> {
    let sequence = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    client
        .query(&format!(
            "INSERT INTO {MIGRATIONS_TABLE} (version, dirty, sequence) VALUES (?, ?, ?)"
        ))
        .bind(version)
        .bind(u8::from(dirty))
        .bind(sequence)
        .execute()
        .await?;
    Ok(())
}

async fn apply(client: &Client, migrations: &[Migration]) -> Result<()> {
    let current = current_version(client).await?;
    if let Some((version, true)) = current {
        bail!("Dirty database version {version}. Fix and force version.");
    }
    let current = current.map(|(v, _)| v);
    if let Some(v) = current
        && !migrations.iter().any(|m| m.version == v)
    {
        bail!("no migration found for version {v}");
    }
    for m in migrations
        .iter()
        .filter(|m| current.is_none_or(|v| m.version > v))
    {
        set_version(client, m.version, true).await?;
        for statement in m.up.split_inclusive(';') {
            if statement.trim().is_empty() {
                continue;
            }
            client
                .query(&literal(statement))
                .execute()
                .await
                .map_err(|e| anyhow!("migration failed in line 0: {statement} (details: {e})"))?;
        }
        set_version(client, m.version, false).await?;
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
        assert_eq!(
            parse("http://localhost:8123/db").err().unwrap().to_string(),
            "unsupported clickhouse dsn scheme \"http\", migrations need the native protocol"
        );
        let e = parse("default:pw@localhost:9000/mainnet").unwrap();
        assert_eq!(
            (e.url.as_str(), e.database.as_str()),
            ("http://localhost:8123", "mainnet")
        );
    }
}
