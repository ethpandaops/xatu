mod cache;
mod client;
pub mod config;
mod context;
mod coordinator;
mod devnet;
mod events;
mod metrics;
mod p2p;
mod peer;

use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow};
use axum::{Router, http::StatusCode};
use tokio::sync::oneshot;
use tokio_util::{
    sync::CancellationToken,
    task::{AbortOnDropHandle, TaskTracker},
};
use xatu_common::{ntp, output, processor::ShippingMethod, version};
use xatu_ethereum::rpcbootstrap as bootstrap;
use xatu_proto::xatu::{ClientMeta, ModuleName};

use crate::{cache::SharedCache, config::Config, context::Context, coordinator::Coordinator};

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
    let coordinator = Coordinator::new(&config.coordinator, &config.ethereum.bootstrap_rpc_url).await?;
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

    let mut servers = Vec::new();
    if !config.metrics_addr.is_empty() {
        tracing::info!("Serving metrics at {}", config.metrics_addr);
        servers.push(serve(&config.metrics_addr, xatu_common::metrics::router()).await?);
    }
    if let Some(addr) = &config.pprof_addr {
        tracing::info!("Serving pprof at {addr}");
        servers.push(xatu_common::pprof::serve(addr).await?);
    }
    if let Some(addr) = &config.probe_addr {
        tracing::info!("Serving probe at {addr}");
        servers.push(serve(addr, probe(config.capture_delay)).await?);
    }
    tracing::info!(version = %version::full(), id = %id, "Starting Xatu in mimicry mode");
    let tasks = Tasks::default();
    let _stop_tasks = tasks.cancel.clone().drop_guard();
    spawn_clock_drift(ctx.clone(), config.ntp_server.clone(), &tasks);

    for sink in ctx.sinks() {
        sink.start().await?;
    }
    let cache = SharedCache::new();
    if config.p2p.enabled() {
        p2p::start(&config.p2p, ctx.clone(), cache.clone(), &tasks).await?;
    }
    coordinator.start(ctx.clone(), config.name.clone(), cache, &tasks);

    let _ = ready.send(());
    shutdown.cancelled().await;
    ctx.flush_fetch_queues(FETCH_FLUSH_TIMEOUT).await;
    tasks.stop().await;
    tracing::info!("Flushing sinks");
    let mut errs = Vec::new();
    for sink in ctx.sinks() {
        if let Err(e) = sink.stop().await {
            errs.push(format!("sink {}: {e:#}", sink.name()));
        }
    }
    for e in &errs {
        tracing::error!(error = %e, "Shutdown step failed");
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(anyhow!(errs.join("\n")))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Tasks {
    tracker: TaskTracker,
    cancel: CancellationToken,
}

impl Tasks {
    pub(crate) fn spawn(&self, task: impl Future<Output = ()> + Send + 'static) {
        let cancel = self.cancel.clone();
        self.tracker
            .spawn(xatu_common::logging::in_task_context(async move {
                cancel.run_until_cancelled(task).await;
            }));
    }

    pub(crate) async fn stop(&self) {
        self.cancel.cancel();
        self.tracker.close();
        self.tracker.wait().await;
    }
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

async fn serve(addr: &str, app: Router) -> Result<AbortOnDropHandle<()>> {
    let listener = xatu_common::net::bind(addr).await?;
    Ok(xatu_common::net::serve(listener, app))
}

fn signed_duration(nanos: i64) -> String {
    let magnitude = xatu_common::duration::format(Duration::from_nanos(nanos.unsigned_abs()));
    if nanos < 0 {
        format!("-{magnitude}")
    } else {
        magnitude
    }
}

fn spawn_clock_drift(ctx: Arc<Context>, server: String, tasks: &Tasks) {
    let cancel = tasks.cancel.clone();
    tasks.spawn(async move {
        ntp::every(Duration::from_secs(300), &cancel, || async {
            match ntp::offset(&server, ntp::DEFAULT_TIMEOUT).await {
                Ok(offset) if offset.as_secs_f64().is_finite() => {
                    let ms = ntp::round_millis(offset);
                    ctx.set_drift_ms(ms);
                    tracing::info!(drift = %signed_duration(ms * 1_000_000), "Updated clock drift");
                }
                Ok(_) => tracing::error!("Failed to sync clock drift: invalid offset"),
                Err(e) => tracing::error!(error = %e, "Failed to sync clock drift"),
            }
        })
        .await;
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
