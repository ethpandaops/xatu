mod cache;
mod client;
pub mod config;
mod context;
mod coordinator;
mod devnet;
mod events;
mod metrics;
mod peer;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow};
use axum::{Router, http::StatusCode};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use xatu_common::{output, processor::ShippingMethod, rpcbootstrap as bootstrap, version};
use xatu_proto::xatu::{ClientMeta, ModuleName};

use crate::{config::Config, context::Context, coordinator::Coordinator};

const FETCH_FLUSH_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    /// config file (default is mimicry.yaml)
    #[arg(long, default_value = "mimicry.yaml")]
    pub config: PathBuf,
    /// metrics address (env: `METRICS_ADDR`). If set, overrides the metrics address in the config file.
    #[arg(long = "metrics-addr")]
    pub metrics_addr: Option<String>,
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let mut config: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &config.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    config.validate()?;
    if let Some(addr) = xatu_common::config::env_or_flag(args.metrics_addr.as_deref(), "METRICS_ADDR") {
        tracing::info!(address = %addr, "Overriding metrics address");
        config.metrics_addr = addr;
    }
    let shutdown = CancellationToken::new();
    let (ready, started) = oneshot::channel();
    tokio::spawn(cancel_on_signal(started, shutdown.clone()));
    start(config, shutdown, ready).await?;
    tracing::info!("Xatu mimicry exited - cya!");
    Ok(())
}

/// Builds the mimicry of a `xatu run` service from its `config` block, with
/// the service `name` as the default name. The returned future sends `ready`
/// once it is up, and runs it until `shutdown` is cancelled; `xatu run` serves
/// its metrics and handles signals.
pub fn service(
    name: &str,
    mut config: serde_yaml::Value,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<impl Future<Output = Result<()>> + use<>> {
    xatu_common::config::set_default(&mut config, &["name"], name.into());
    let mut config: Config = xatu_common::config::from_value(config)?;
    config.metrics_addr.clear();
    config.validate()?;
    Ok(start(config, shutdown, ready))
}

async fn start(config: Config, shutdown: CancellationToken, ready: oneshot::Sender<()>) -> Result<()> {
    let _otel = xatu_common::observability::setup(&config.tracing, "xatu-el-mimicry", &version::short())?;
    let bootstrap = match config.ethereum.bootstrap_rpc_url.as_str() {
        "" => None,
        url => {
            let bootstrap = bootstrap::Bootstrap::shared(url)
                .map_err(|e| anyhow!("validate ethereum.bootstrapRpcUrl: {e:#}"))?;
            bootstrap
                .current_status()
                .await
                .map_err(|e| anyhow!("validate ethereum.bootstrapRpcUrl: {e:#}"))?;
            Some(bootstrap)
        }
    };

    let sinks = output::new_sinks(&config.outputs, ShippingMethod::Async)?;
    let coordinator = Coordinator::new(&config.coordinator).await?;
    let key = if config.ethereum.private_key.is_empty() {
        secp256k1::SecretKey::new(&mut rand::rng())
    } else {
        config::parse_private_key(&config.ethereum.private_key).context("invalid ethereum.privateKey")?
    };
    let id = uuid::Uuid::new_v4().to_string();
    let base_meta = ClientMeta {
        labels: config.labels.clone(),
        ..version::client_meta(&config.name, &id, ModuleName::ElMimicry)
    };
    let ctx = Arc::new(Context::new(
        base_meta,
        sinks,
        config.ethereum.clone(),
        config.capture_delay,
        key,
        coordinator.status_reporter(),
        bootstrap,
    ));

    if !config.metrics_addr.is_empty() {
        tracing::info!("Serving metrics at {}", config.metrics_addr);
        serve(&config.metrics_addr, xatu_common::metrics::router()).await?;
    }
    if let Some(addr) = &config.pprof_addr {
        tracing::info!("Serving pprof at {addr}");
        xatu_common::pprof::serve(addr).await?;
    }
    if let Some(addr) = &config.probe_addr {
        tracing::info!("Serving probe at {addr}");
        serve(addr, probe(config.capture_delay)).await?;
    }
    tracing::info!(version = %version::full(), id = %id, "Starting Xatu in mimicry mode");
    spawn_clock_drift(ctx.clone(), config.ntp_server.clone());

    for sink in ctx.sinks() {
        sink.start().await?;
    }
    coordinator.start(ctx.clone(), config.name.clone());

    let _ = ready.send(());
    shutdown.cancelled().await;
    ctx.flush_fetch_queues(FETCH_FLUSH_TIMEOUT).await;
    tracing::info!("Flushing sinks");
    for sink in ctx.sinks() {
        sink.stop().await?;
    }
    Ok(())
}

/// Effective config after defaults, plus keys the YAML set that the config
/// ignores.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let mut ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config: Config = xatu_common::config::load(path)?;
    let mut effective = serde_json::to_value(&config)?;
    effective["outputs"] = xatu_common::parity::outputs(&config.outputs)?;
    let raw = &config.coordinator.config;
    let (typed, nested) = match config.coordinator.coordinator_type.as_str() {
        "static" => typed_with_ignored::<config::StaticConfig>(raw.as_ref())?,
        "xatu" => typed_with_ignored::<config::XatuCoordinatorConfig>(raw.as_ref())?,
        _ => (serde_json::to_value(raw)?, Vec::new()),
    };
    effective["coordinator"]["config"] = typed;
    ignored.extend(nested.into_iter().map(|k| format!("coordinator.config.{k}")));
    Ok((effective, ignored))
}

fn typed_with_ignored<T: serde::de::DeserializeOwned + serde::Serialize>(
    raw: Option<&serde_yaml::Value>,
) -> Result<(serde_json::Value, Vec<String>)> {
    let mut value = raw
        .cloned()
        .filter(|v| !v.is_null())
        .unwrap_or(serde_yaml::Value::Mapping(serde_yaml::Mapping::default()));
    xatu_common::config::strip_nulls(&mut value);
    let mut ignored = Vec::new();
    let typed: T = serde_ignored::deserialize(value, |p| ignored.push(p.to_string()))?;
    Ok((serde_json::to_value(&typed)?, ignored))
}

async fn cancel_on_signal(started: oneshot::Receiver<()>, shutdown: CancellationToken) {
    if started.await.is_ok() {
        tracing::info!("Caught signal: {}", xatu_common::signal::wait().await);
        shutdown.cancel();
    }
}

fn probe(capture_delay: Duration) -> Router {
    let started = Instant::now();
    Router::new().fallback(move || async move {
        if started.elapsed() > capture_delay {
            (StatusCode::OK, "OK")
        } else {
            (StatusCode::SERVICE_UNAVAILABLE, "Service is not ready yet")
        }
    })
}

async fn serve(addr: &str, app: Router) -> Result<()> {
    let listener = xatu_common::net::bind(addr).await?;
    xatu_common::net::serve(listener, app);
    Ok(())
}

fn signed_duration(nanos: i64) -> String {
    let magnitude = xatu_common::duration::format(Duration::from_nanos(nanos.unsigned_abs()));
    if nanos < 0 {
        format!("-{magnitude}")
    } else {
        magnitude
    }
}

fn spawn_clock_drift(ctx: Arc<Context>, server: String) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(300));
        loop {
            tick.tick().await;
            let client = rsntp::AsyncSntpClient::new();
            match client.synchronize(server.as_str()).await {
                Ok(res) => match res.clock_offset().as_secs_f64() {
                    offset if offset.is_finite() => {
                        let ms = (offset * 1000.0).round() as i64;
                        let nanos = ms * 1_000_000;
                        ctx.set_drift_ms(ms);
                        tracing::info!(drift = %signed_duration(nanos), "Updated clock drift");
                    }
                    _ => tracing::error!("Failed to sync clock drift: invalid offset"),
                },
                Err(e) => tracing::error!(error = %e, "Failed to sync clock drift"),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::signed_duration;

    #[test]
    fn signed_durations_keep_their_sign() {
        assert_eq!(signed_duration(0), "0s");
        assert_eq!(signed_duration(1_234_567), "1.234567ms");
        assert_eq!(signed_duration(-1_500), "-1.5µs");
        assert_eq!(signed_duration(90_500_000_000), "1m30.5s");
        assert_eq!(signed_duration(3_600_000_000_000), "1h0m0s");
    }
}
