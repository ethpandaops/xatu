use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use serde::Deserialize;
use xatu_clickhouse::Writer;
use xatu_clickhouse::config::ClickHouseConfig;
use xatu_clickhouse::route::Route;
use xatu_clickhouse::telemetry::Metrics;
use xatu_proto::xatu::DecoratedEvent;

#[derive(Deserialize)]
struct Fixture {
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    event: serde_json::Value,
    #[serde(default = "one_copy")]
    copies: usize,
    #[serde(default)]
    readback: BTreeMap<String, Readback>,
}

#[derive(Deserialize)]
struct Readback {
    order_by: String,
    #[serde(default)]
    final_rows: bool,
    rows: Vec<BTreeMap<String, String>>,
}

struct Expected {
    order_by: String,
    final_rows: bool,
    columns: Vec<String>,
    rows: Vec<BTreeMap<String, String>>,
}

fn one_copy() -> usize {
    1
}

fn fixture(source: &str) -> anyhow::Result<Fixture> {
    let mut yaml: serde_yaml::Value = serde_yaml::from_str(source)?;
    yaml.apply_merge()?;
    Ok(serde_yaml::from_value(yaml)?)
}

async fn write_and_read_back(
    dsn: &str,
    cases: Vec<Case>,
) -> anyhow::Result<BTreeMap<String, (Expected, Vec<BTreeMap<String, String>>)>> {
    let admin = xatu_clickhouse::dsn::client(dsn, &xatu_clickhouse::config::TlsConfig::default())?;
    let schema = admin.database().to_string();
    let database = format!("xatu_row_readback_{}", uuid::Uuid::new_v4().simple());
    admin.execute(&format!("CREATE DATABASE {database}")).await?;
    let result = write_and_read_back_into(dsn, &admin, &schema, &database, cases).await;
    admin.execute(&format!("DROP DATABASE {database} SYNC")).await?;
    result
}

async fn write_and_read_back_into(
    dsn: &str,
    admin: &xatu_clickhouse::Client,
    schema: &str,
    database: &str,
    cases: Vec<Case>,
) -> anyhow::Result<BTreeMap<String, (Expected, Vec<BTreeMap<String, String>>)>> {
    let mut expected: BTreeMap<String, Expected> = BTreeMap::new();
    let mut events = Vec::new();
    for case in cases {
        if case.readback.is_empty() {
            continue;
        }
        let event = Arc::new(serde_json::from_value::<DecoratedEvent>(case.event)?);
        events.extend(std::iter::repeat_n(event, case.copies));
        for (table, readback) in case.readback {
            let entry = expected.entry(table.clone()).or_insert_with(|| Expected {
                order_by: readback.order_by.clone(),
                final_rows: readback.final_rows,
                columns: Vec::new(),
                rows: Vec::new(),
            });
            anyhow::ensure!(
                entry.final_rows == readback.final_rows && entry.order_by == readback.order_by,
                "inconsistent readback settings for {table}"
            );
            for row in &readback.rows {
                for column in row.keys() {
                    if !entry.columns.contains(column) {
                        entry.columns.push(column.clone());
                    }
                }
            }
            entry.rows.extend(readback.rows);
        }
    }

    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all()
        .into_iter()
        .filter(|r| expected.contains_key(r.table_name()))
        .map(Arc::from)
        .collect();
    for route in &routes {
        let table = route.table_name();
        let engine = if expected[table].final_rows {
            let keys: Vec<String> = admin.fetch_all(&format!(
                "SELECT sorting_key FROM system.tables WHERE database = '{schema}' AND name = '{table}_local'"
            )).await?;
            anyhow::ensure!(keys.len() == 1, "missing local sorting key for {table}");
            format!("ReplacingMergeTree(updated_date_time) ORDER BY ({})", keys[0])
        } else {
            "MergeTree ORDER BY tuple()".into()
        };
        admin
            .execute(&format!(
                "CREATE TABLE {database}.{table} AS {schema}.{table} ENGINE = {engine}"
            ))
            .await?;
    }

    let base = dsn.rsplit_once('/').map_or(dsn, |(b, _)| b);
    let cfg: ClickHouseConfig =
        serde_yaml::from_str(&format!("dsn: {base}/{database}\nwriter: {{maxRetries: 0}}"))?;
    let mut writer = Writer::new(&cfg, Metrics::new("xatu", "row_readback_test"))?;
    writer.register_routes(&routes);
    let writer = Arc::new(writer);
    let table_events: HashMap<&'static str, Vec<Arc<DecoratedEvent>>> = routes
        .iter()
        .map(|r| {
            let accepted = events
                .iter()
                .filter(|e| r.event_names().contains(&xatu_clickhouse::router::event_name(e)))
                .cloned()
                .collect();
            (r.table_name(), accepted)
        })
        .collect();
    let flushed = writer.flush_table_events(table_events).await;
    writer.stop().await;
    if let Some(e) = flushed.error_message() {
        anyhow::bail!("insert failed: {e}");
    }

    let mut read = BTreeMap::new();
    for (table, want) in expected {
        let fields: Vec<String> = want
            .columns
            .iter()
            .map(|c| format!("'{c}', ifNull(toString(`{c}`), 'NULL')"))
            .collect();
        let final_clause = if want.final_rows { "FINAL" } else { "" };
        let rows: Vec<String> = admin
            .fetch_all(&format!(
                "SELECT toJSONString(map({})) FROM {database}.{table} {final_clause} ORDER BY `{}` SETTINGS session_timezone = 'UTC'",
                fields.join(", "),
                want.order_by
            ))
            .await?;
        let got = rows
            .iter()
            .map(|r| serde_json::from_str(r))
            .collect::<Result<Vec<BTreeMap<String, String>>, _>>()?;
        read.insert(table, (want, got));
    }
    Ok(read)
}

async fn assert_rows_read_back(dsn: &str) -> anyhow::Result<()> {
    for (source, minimum_tables) in [
        (include_str!("fixtures/row_contract.yaml"), 6),
        (include_str!("fixtures/wap_row_contract.yaml"), 6),
        (include_str!("fixtures/orbit_row_contract.yaml"), 5),
    ] {
        let read = write_and_read_back(dsn, fixture(source)?.cases).await?;
        assert!(
            read.len() >= minimum_tables,
            "the fixture reads back at least {minimum_tables} tables, got {:?}",
            read.keys().collect::<Vec<_>>()
        );
        for (table, (want, got)) in read {
            assert_eq!(got, want.rows, "{table}");
        }
    }
    Ok(())
}

fn test_dsn(var: &str, default: &str) -> String {
    std::env::var(var).unwrap_or_else(|_| default.into())
}

#[tokio::test]
#[ignore = "needs ClickHouse with the xatu schema and its native port at XATU_CLICKHOUSE_TEST_DSN (default clickhouse://default@127.0.0.1:9000/default)"]
async fn rows_written_over_the_native_protocol_read_back_column_for_column() -> anyhow::Result<()> {
    assert_rows_read_back(&test_dsn(
        "XATU_CLICKHOUSE_TEST_DSN",
        "clickhouse://default@127.0.0.1:9000/default",
    ))
    .await
}

#[tokio::test]
#[ignore = "needs ClickHouse with the xatu schema and its HTTP port at XATU_CLICKHOUSE_TEST_HTTP_DSN (default http://default@127.0.0.1:8123/default)"]
async fn rows_written_over_http_read_back_column_for_column() -> anyhow::Result<()> {
    assert_rows_read_back(&test_dsn(
        "XATU_CLICKHOUSE_TEST_HTTP_DSN",
        "http://default@127.0.0.1:8123/default",
    ))
    .await
}
