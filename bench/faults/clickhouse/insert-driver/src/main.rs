//! Writes one batch of identical `beacon_api_eth_v1_events_head` rows through the Rust ClickHouse writer and prints
//! one JSON line: whether the flush succeeded, how long it took, its retries and the `chgo_pool_*` gauges after it.
//!
//! Usage: insert-driver <dsn> <rows> <queryTimeout> <maxRetries>

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use xatu_clickhouse::Writer;
use xatu_clickhouse::config::ClickHouseConfig;
use xatu_clickhouse::route::Route;
use xatu_clickhouse::telemetry::Metrics;
use xatu_proto::xatu::DecoratedEvent;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let [_, dsn, rows, timeout, retries] = args.as_slice() else {
        anyhow::bail!("usage: insert-driver <dsn> <rows> <queryTimeout> <maxRetries>");
    };
    let cfg: ClickHouseConfig = serde_yaml::from_str(&format!(
        "dsn: {dsn}\nfailOnMissingTables: false\nchgo: {{queryTimeout: {timeout}, maxRetries: {retries}, retryBaseDelay: 100ms, retryMaxDelay: 200ms, poolMetricsInterval: 1s}}\ndefaults: {{insertSettings: {{insert_distributed_sync: 1, insert_quorum: 0}}}}"
    ))?;
    let metrics = Metrics::new("xatu", "insert_driver");
    let mut writer = Writer::new(&cfg, metrics.clone())?;
    let routes: Vec<Arc<dyn Route>> = xatu_clickhouse::route::all().into_iter().map(Arc::from).collect();
    writer.register_routes(&routes);
    let writer = Arc::new(writer);
    writer.start().await?;
    let event: Arc<DecoratedEvent> = Arc::new(serde_json::from_str(
        r#"{"event":{"name":"BEACON_API_ETH_V1_EVENTS_HEAD_V2","date_time":"2026-01-01T00:00:00Z"},"eth_v1_events_head_v2":{"slot":"7","block":"0x01"}}"#,
    )?);
    let events = vec![event; rows.parse()?];
    let start = Instant::now();
    let res = writer
        .flush_table_events(HashMap::from([("beacon_api_eth_v1_events_head", events)]))
        .await;
    let flush_s = start.elapsed().as_secs_f64();
    tokio::time::sleep(Duration::from_secs(3)).await;
    let out = serde_json::json!({
        "flush_ok": res.is_ok(),
        "error": res.error_message(),
        "flush_s": (flush_s * 100.0).round() / 100.0,
        "write_retries": metrics.write_retries.with_label_values(&["insert_beacon_api_eth_v1_events_head"]).get(),
        "pool": {
            "acquired": metrics.chgo_pool_acquired_resources.get(),
            "idle": metrics.chgo_pool_idle_resources.get(),
            "total": metrics.chgo_pool_total_resources.get(),
            "max": metrics.chgo_pool_max_resources.get(),
        },
    });
    writer.stop().await;
    println!("{out}");
    Ok(())
}
