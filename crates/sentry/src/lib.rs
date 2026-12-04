use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use anyhow::{Context, Result, anyhow};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

mod beacon;
mod block;
mod cache;
pub mod config;
mod events;
mod execution;
mod forkchoice;
mod hexfmt;
mod networks;
mod produce_block_v4;
mod schedules;
mod sentry;
mod sse;
mod wallclock;

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    #[arg(
        long,
        default_value = "sentry.yaml",
        help = "config file (default is sentry.yaml)"
    )]
    pub config: PathBuf,
    #[arg(
        long = "output-authorization",
        help = "event ingester authorization secret (env: OUTPUT_AUTHORIZATION). If set, overrides the secret in the config file, and adds the secret to all Xatu outputs."
    )]
    pub output_authorization: Option<String>,
    #[arg(
        long,
        help = "configuration preset (env: PRESET). If set, overrides the configuration preset in the config file. See README.md for more information."
    )]
    pub preset: Option<String>,
    #[arg(
        long = "beacon-node-url",
        help = "beacon node URL (env: BEACON_NODE_URL). If set, overrides the beacon node URL in the config file."
    )]
    pub beacon_node_url: Option<String>,
    #[arg(
        long = "metrics-addr",
        help = "metrics address (env: METRICS_ADDR). If set, overrides the metrics address in the config file."
    )]
    pub metrics_addr: Option<String>,
}

fn flag_or_env(flag: Option<&String>, env: &str) -> Option<String> {
    let env = std::env::var(env).ok().filter(|v| !v.is_empty());
    env.or_else(|| flag.filter(|v| !v.is_empty()).cloned())
}

impl Args {
    fn overrides(&self) -> config::Overrides {
        config::Overrides {
            xatu_output_auth: flag_or_env(self.output_authorization.as_ref(), "AUTHORIZATION"),
            preset: flag_or_env(self.preset.as_ref(), "PRESET"),
            beacon_node_url: flag_or_env(self.beacon_node_url.as_ref(), "BEACON_NODE_URL"),
            metrics_addr: flag_or_env(self.metrics_addr.as_ref(), "METRICS_ADDR"),
        }
    }
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let overrides = args.overrides();
    let mut file = config::read(&args.config, args.preset.is_some())?;
    xatu_common::logging::init(&log, &file.config.logging_level, "");
    if let Some(preset) = &args.preset {
        tracing::info!("Overriding sentry configuration with preset");
        file.set_preset(preset);
    }
    tracing::info!("Config loaded");

    let (config, preset) = file.resolve(&overrides)?;
    let shutdown = CancellationToken::new();
    let (ready, started) = oneshot::channel();
    tokio::spawn(cancel_on_signal(started, shutdown.clone()));
    start(
        config,
        preset,
        overrides.xatu_output_auth.is_some(),
        shutdown,
        ready,
    )
    .await?;
    tracing::info!("Xatu sentry exited - cya!");
    Ok(())
}

/// Builds the sentry of a `xatu run` service from its `config` block, with the
/// service `name` as the default name. The returned future sends `ready` once
/// it is up, and runs it until `shutdown` is cancelled; `xatu run` serves its
/// metrics and handles signals.
pub fn service(
    name: &str,
    config: serde_yaml::Value,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<impl Future<Output = Result<()>> + use<>> {
    let (mut config, preset) = config::File::from_value(config)?.resolve(&config::Overrides::default())?;
    if config.name.is_empty() {
        config.name = name.to_string();
    }
    config.metrics_addr.clear();
    Ok(start(config, preset, false, shutdown, ready))
}

async fn start(
    config: config::Config,
    preset: Option<&'static config::Preset>,
    output_auth_overridden: bool,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    let _otel =
        xatu_common::observability::setup(&config.tracing, "xatu-sentry", &xatu_common::version::short())?;

    let sinks = xatu_common::log_context!(module = "sentry").in_scope(|| {
        xatu_common::output::new_sinks(&config.outputs, xatu_common::processor::ShippingMethod::Async)
    })?;

    let mut committees = config.beacon_committees_enabled();
    let attestation_subscribed = config
        .ethereum
        .beacon_subscriptions
        .as_ref()
        .map_or(DEFAULT_SUBSCRIBES_ATTESTATION, |t| {
            t.iter().any(|t| t == "attestation")
        });
    if attestation_subscribed {
        tracing::info!(
            module = "sentry",
            "Enabling beacon committees as we are subscribed to attestation events"
        );
        committees = true;
    }
    if config.beacon_committees_enabled() {
        tracing::info!(
            module = "sentry",
            "Enabling beacon committees as we need to fetch them on interval"
        );
    }
    if config.proposer_duty_enabled() {
        tracing::info!(
            module = "sentry",
            "Enabling proposer duties as we need to fetch them on interval"
        );
    }
    let (beacon, duty_rx) =
        beacon::BeaconNode::new(&config.ethereum, committees, config.proposer_duty_enabled())?;

    if output_auth_overridden {
        tracing::info!(module = "sentry", "Overriding output authorization");
    }

    if !config.metrics_addr.is_empty() {
        tracing::info!(module = "sentry", "Serving metrics at {}", config.metrics_addr);
        let addr = xatu_common::metrics::normalize_addr(&config.metrics_addr);
        let listener = tokio::net::TcpListener::bind(&addr)
            .await
            .map_err(|e| anyhow!("listen tcp {}: bind: {}", config.metrics_addr, os_error_text(&e)))?;
        tokio::spawn(async move {
            if let Err(e) = axum::serve(listener, xatu_common::metrics::router()).await {
                tracing::error!(module = "sentry", error = %e, "metrics server failed");
            }
        });
    }
    if let Some(addr) = &config.pprof_addr {
        tracing::info!(module = "sentry", "Serving pprof at {addr}");
        xatu_common::pprof::serve(addr).await?;
    }

    let s = sentry::Sentry::new(
        config,
        preset.map_or_else(String::new, |p| p.name.to_string()),
        beacon.clone(),
        sinks.clone(),
    );
    tracing::info!(
        module = "sentry",
        version = %xatu_common::version::full(),
        id = %s.id(),
        "Starting Xatu in sentry mode"
    );
    let is_ready = Arc::new(AtomicBool::new(false));
    s.spawn_duty_watcher(duty_rx, is_ready.clone());

    let ntp = s.clone();
    s.spawn_producer(async move {
        let mut t = tokio::time::interval(Duration::from_secs(300));
        loop {
            t.tick().await;
            if let Err(e) = ntp.sync_clock_drift().await {
                tracing::error!(module = "sentry", error = %e, "Failed to sync clock drift");
            }
        }
    });

    for sink in &sinks {
        tracing::info!(
            module = "sentry",
            r#type = sink.sink_type(),
            name = sink.name(),
            "Starting sink"
        );
        sink.start()
            .instrument(xatu_common::log_context!(module = "sentry"))
            .await
            .context("starting sink")?;
    }

    let summary = s.clone();
    tracing::info!(
        module = "sentry",
        interval = SUMMARY_INTERVAL.as_nanos() as u64,
        "Starting summary"
    );
    s.spawn_producer(async move {
        let mut t = tokio::time::interval(SUMMARY_INTERVAL);
        t.tick().await;
        loop {
            t.tick().await;
            summary.print_summary(SUMMARY_INTERVAL);
        }
    });

    if !s.config.ethereum.override_network_name.is_empty() {
        tracing::info!(
            module = "sentry",
            network = %s.config.ethereum.override_network_name,
            "Overriding network name"
        );
    }

    let main = {
        let s = s.clone();
        async move {
            tracing::info!(module = "consensus/beacon", "Starting beacon...");
            s.beacon.bootstrap().await;
            s.beacon.spawn_pollers();
            tracing::info!(module = "consensus/beacon", "Beacon started!");
            s.beacon.start_services().await?;
            is_ready.store(true, std::sync::atomic::Ordering::Relaxed);
            s.on_ready().await?;
            std::future::pending::<Result<()>>().await
        }
    };

    let _ = ready.send(());
    tokio::select! {
        r = main => r?,
        () = shutdown.cancelled() => {}
    }
    tokio::time::timeout(SHUTDOWN_TIMEOUT, s.shutdown())
        .await
        .map_err(|_| anyhow!("context deadline exceeded"))??;
    Ok(())
}

async fn cancel_on_signal(started: oneshot::Receiver<()>, shutdown: CancellationToken) {
    if started.await.is_err() {
        return;
    }
    let terminated = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            tracing::info!(module = "sentry", "Caught signal: interrupt");
        }
        () = terminated => {
            tracing::info!(module = "sentry", "Caught signal: terminated");
        }
    }
    shutdown.cancel();
}

const DEFAULT_SUBSCRIBES_ATTESTATION: bool = true;

const SUMMARY_INTERVAL: Duration = Duration::from_secs(60);

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(240);

fn os_error_text(e: &std::io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

/// Effective config after defaults and the preset, plus keys the YAML set
/// that the config ignores.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<config::Config>(path)?;
    let (config, _) = config::read(path, false)?.resolve(&config::Overrides::default())?;
    let mut effective = serde_json::to_value(&config)?;
    effective["outputs"] = xatu_common::parity::outputs(&config.outputs)?;
    Ok((effective, ignored))
}
