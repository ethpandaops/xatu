pub mod config;
pub mod duties;
pub mod event;
pub mod input;
pub mod metrics;
pub mod processor;
pub mod sharding;
pub mod ssz;
mod util;
pub mod wallclock;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use xatu_common::{
    output::{Event, Sink},
    processor::ShippingMethod,
    version,
};
use xatu_proto::xatu::{
    ClientMeta, DecoratedEvent, ModuleName,
    client_meta::{
        Ethereum,
        ethereum::{Consensus, Execution, Network},
    },
    event::Name,
};

use crate::{
    config::Config,
    duties::Duties,
    event::TraceEvent,
    input::Lines,
    metrics::Metrics,
    processor::{Processor, ProcessorParts, UNKNOWN},
    sharding::UnifiedSharder,
    wallclock::Wallclock,
};

pub(crate) const MODULE: &str = "cl-mimicry";

const CLOCK_DRIFT_INTERVAL: Duration = Duration::from_secs(300);
const INPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    /// config file (default is cl-mimicry.yaml)
    #[arg(long, default_value = "cl-mimicry.yaml")]
    pub config: PathBuf,
    /// metrics address (env: `METRICS_ADDR`). If set, overrides the metrics address in the config file.
    #[arg(long = "metrics-addr")]
    pub metrics_addr: Option<String>,
}

fn metrics_addr_override(args: &Args) -> Option<String> {
    std::env::var("METRICS_ADDR")
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| args.metrics_addr.clone().filter(|v| !v.is_empty()))
}

fn known_network(name: &str) -> Option<(i64, u64)> {
    match name {
        "mainnet" => Some((1_606_824_023, 1)),
        "sepolia" => Some((1_655_733_600, 11_155_111)),
        "holesky" => Some((1_695_902_400, 17_000)),
        "hoodi" => Some((1_742_213_400, 560_048)),
        _ => None,
    }
}

struct Output {
    sinks: Vec<Arc<dyn Sink>>,
    metrics: Metrics,
    network: String,
}

fn event_name(event: &DecoratedEvent) -> Option<Name> {
    event.event.as_ref().and_then(|e| Name::try_from(e.name).ok())
}

fn is_rpc_batch(batch: &[DecoratedEvent]) -> bool {
    batch.first().and_then(event_name).is_some_and(|n| {
        matches!(
            n,
            Name::Libp2pTraceRecvRpc | Name::Libp2pTraceSendRpc | Name::Libp2pTraceDropRpc
        ) || n.as_str_name().starts_with("LIBP2P_TRACE_RPC_META_")
    })
}

impl Output {
    async fn handle(&self, batch: Vec<DecoratedEvent>) {
        if batch.is_empty() {
            return;
        }
        for event in &batch {
            let name = event_name(event).map_or(UNKNOWN, |n| n.as_str_name());
            self.metrics.add_decorated_event(1.0, name, &self.network);
        }
        let rpc = is_rpc_batch(&batch);
        let events: Vec<Event> = batch.into_iter().map(Arc::new).collect();
        for sink in &self.sinks {
            if rpc {
                if let Err(e) = sink.handle_new_decorated_events(events.clone()).await {
                    tracing::error!(module = MODULE, sink = sink.sink_type(), error = %e, "Failed to send events to sink");
                }
                continue;
            }
            for event in &events {
                if let Err(e) = sink.handle_new_decorated_event(event.clone()).await {
                    tracing::error!(module = MODULE, sink = sink.sink_type(), error = %e, "Failed to send event to sink");
                }
            }
        }
    }
}

async fn worker(lines: Lines, processor: Arc<Processor>, output: Arc<Output>) {
    while let Ok(line) = lines.recv().await {
        tokio::task::consume_budget().await;
        let event = match TraceEvent::from_json_line(&line) {
            Ok(e) => e,
            Err(e) => {
                tracing::error!(module = MODULE, error = %format!("{e:#}"), "Failed to decode hermes event");
                continue;
            }
        };
        match processor.handle_hermes_event(&event) {
            Ok(batches) => {
                for batch in batches {
                    output.handle(batch).await;
                }
            }
            Err(e) => {
                tracing::error!(module = MODULE, error = %format!("{e:#}"), "Failed to handle hermes event");
            }
        }
    }
}

async fn serve_metrics(addr: &str) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(xatu_common::metrics::normalize_addr(addr))
        .await
        .with_context(|| format!("failed to bind metrics address {addr}"))?;
    tracing::info!(module = MODULE, "Serving metrics at {addr}");
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, xatu_common::metrics::router()).await {
            tracing::error!(module = MODULE, error = %e, "metrics server failed");
        }
    });
    Ok(())
}

async fn serve_probe(addr: &str) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(xatu_common::metrics::normalize_addr(addr))
        .await
        .with_context(|| format!("failed to bind probe address {addr}"))?;
    tracing::info!(module = MODULE, "Serving probe at {addr}");
    let app = axum::Router::new().fallback(|| async { "OK" });
    tokio::spawn(async move {
        if let Err(e) = axum::serve(listener, app).await {
            tracing::error!(module = MODULE, error = %e, "probe server failed");
        }
    });
    Ok(())
}

async fn sync_clock_drift(server: &str, drift: &AtomicI64) -> Result<()> {
    let mut client = rsntp::AsyncSntpClient::new();
    client.set_timeout(Duration::from_secs(5));
    let result = client.synchronize(server).await?;
    let offset = result.clock_offset();
    let abs = i64::try_from(offset.abs_as_std_duration()?.as_nanos()).unwrap_or(i64::MAX);
    let nanos = abs * i64::from(offset.signum());
    drift.store(nanos, Ordering::Relaxed);
    tracing::info!(module = MODULE, drift = nanos, "Updated clock drift");
    Ok(())
}

fn start_clock_drift_sync(server: String, drift: Arc<AtomicI64>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(CLOCK_DRIFT_INTERVAL);
        loop {
            ticker.tick().await;
            if let Err(e) = sync_clock_drift(&server, &drift).await {
                tracing::error!(module = MODULE, error = %e, "Failed to sync clock drift");
            }
        }
    });
}

/// Effective config after defaults, plus keys the YAML set that Rust ignores,
/// for the Go-versus-Rust config parity check.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config: Config = xatu_common::config::load(path)?;
    let mut effective = serde_json::to_value(&config)?;
    effective["outputs"] = xatu_common::parity::outputs(&config.outputs)?;
    Ok((effective, ignored))
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let mut cfg: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &cfg.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    cfg.validate()?;
    if let Some(addr) = metrics_addr_override(&args) {
        tracing::info!(module = MODULE, address = %addr, "Overriding metrics address");
        cfg.metrics_addr = addr;
    }
    let _otel = xatu_common::observability::setup(
        &cfg.tracing,
        &version::with_component("CL_MIMICRY"),
        &version::short(),
    )?;
    if let Some(addr) = &cfg.pprof_addr {
        tracing::info!(module = MODULE, "Serving pprof at {addr}");
        xatu_common::pprof::serve(addr).await?;
    }

    let sinks = xatu_common::output::new_sinks(&cfg.outputs, ShippingMethod::Async)?;
    let sharder = UnifiedSharder::new(&cfg.sharding, true).context("failed to create sharder")?;

    let (genesis, network_id) = known_network(&cfg.ethereum.network).unwrap_or((0, 0));
    let input = cfg.input.clone();
    let genesis = if input.genesis_time != 0 {
        input.genesis_time
    } else {
        genesis
    };
    let network_id = if input.network_id != 0 {
        input.network_id
    } else {
        network_id
    };
    if genesis == 0 {
        anyhow::bail!(
            "unknown genesis for network {:?}: set input.genesisTime",
            cfg.ethereum.network
        );
    }
    let wallclock = Wallclock::new(genesis, input.seconds_per_slot, input.slots_per_epoch);
    let duties = match &input.committees_file {
        Some(path) if !path.as_os_str().is_empty() => Duties::load(path, input.slots_per_epoch)?,
        _ => Duties::default(),
    };

    if !cfg.metrics_addr.is_empty() {
        serve_metrics(&cfg.metrics_addr).await?;
    }
    if let Some(addr) = &cfg.probe_addr {
        serve_probe(addr).await?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    tracing::info!(module = MODULE, version = %version::full(), id = %id, "Starting Xatu in consensus layer mimicry mode");
    tracing::info!(module = MODULE, "{}", cfg.sharding.log_summary());

    let clock_drift = Arc::new(AtomicI64::new(0));
    start_clock_drift_sync(cfg.ntp_server.clone(), clock_drift.clone());

    for sink in &sinks {
        sink.start().await?;
    }

    let client_meta = ClientMeta {
        name: cfg.name.clone(),
        version: version::short(),
        id,
        implementation: version::IMPLEMENTATION.into(),
        os: version::os().into(),
        clock_drift: 0,
        ethereum: Some(Ethereum {
            network: Some(Network {
                name: cfg.ethereum.network.clone(),
                id: network_id,
            }),
            execution: Some(Execution::default()),
            consensus: Some(Consensus::default()),
        }),
        labels: cfg.labels.clone(),
        module_name: ModuleName::ClMimicry as i32,
        ..Default::default()
    };
    let metrics = Metrics::new();
    let processor = Arc::new(Processor::new(ProcessorParts {
        duties: Arc::new(duties),
        metrics: metrics.clone(),
        client_meta,
        sharder,
        wallclock,
        clock_drift,
        events: cfg.events.clone(),
    }));
    let output = Arc::new(Output {
        sinks: sinks.clone(),
        metrics,
        network: processor.network().to_string(),
    });

    let (stop_input, input_stopped) = tokio::sync::watch::channel(false);
    let (lines, input_handle) = input::start(&input, input_stopped).await?;
    let mut workers = tokio::task::JoinSet::new();
    for _ in 0..input.workers() {
        workers.spawn(worker(lines.clone(), processor.clone(), output.clone()));
    }

    let exit_at_eof = input.exit_at_eof && input.input_type == "file";
    let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    tokio::select! {
        _ = tokio::signal::ctrl_c() => tracing::info!(module = MODULE, "Caught signal: interrupt"),
        _ = sigterm.recv() => tracing::info!(module = MODULE, "Caught signal: terminated"),
        () = async {
            let _ = input_handle.await;
            while workers.join_next().await.is_some() {}
        }, if exit_at_eof => tracing::info!(module = MODULE, "Input exhausted"),
    }

    let _ = stop_input.send(true);
    let _ = tokio::time::timeout(INPUT_DRAIN_TIMEOUT, async {
        while workers.join_next().await.is_some() {}
    })
    .await;
    tracing::info!(module = MODULE, "Flushing sinks");
    for sink in &sinks {
        sink.stop().await?;
    }
    Ok(())
}
