//! Xatu cannon: derives canonical beacon chain events from a beacon node, tracking
//! progress through the Xatu coordinator.

mod beacon;
mod blockarchive;
mod config;
mod convert;
mod coordinator;
mod derivers;
mod events;
mod execution;
mod gloas;
mod iterator;
mod location;
mod output;
mod phase0;
mod pq;
mod pq_registrations;
mod steps;
mod util;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result};
use tokio::{sync::oneshot, task::JoinSet};
use tokio_util::sync::{CancellationToken, DropGuard};
use uuid::Uuid;
use xatu_common::{ntp, output as sinks, version};
use xatu_proto::{
    pbjson_types::Int64Value,
    xatu::{ClientMeta, ModuleName, client_meta},
};

pub use config::Config;

use crate::{
    beacon::BeaconNode,
    config::{DeriverConfig, Overrides},
    coordinator::Coordinator,
    derivers::{DERIVERS, Deriver},
    events::Ctx,
    iterator::BackfillingCheckpoint,
    output::Output,
};

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    #[arg(
        long,
        default_value = "cannon.yaml",
        help = "config file (default is cannon.yaml)"
    )]
    pub config: PathBuf,
    #[arg(
        long = "cannon-xatu-output-authorization",
        help = "ignored: cannon has no xatu outputs (env: CANNON_XATU_OUTPUT_AUTHORIZATION)"
    )]
    pub xatu_output_authorization: Option<String>,
    #[arg(
        long = "cannon-xatu-coordinator-authorization",
        help = "sets the authorization secret for the xatu coordinator (env: CANNON_XATU_COORDINATOR_AUTHORIZATION)"
    )]
    pub xatu_coordinator_authorization: Option<String>,
    #[arg(
        long = "cannon-beacon-node-url",
        help = "sets the beacon node url (env: CANNON_BEACON_NODE_URL)"
    )]
    pub beacon_node_url: Option<String>,
    #[arg(
        long = "cannon-beacon-node-authorization-header",
        help = "sets the beacon node authorization header (env: CANNON_BEACON_NODE_AUTHORIZATION_HEADER)"
    )]
    pub beacon_node_authorization_header: Option<String>,
    #[arg(
        long = "cannon-network-name",
        help = "sets the network name (env: CANNON_NETWORK_NAME)"
    )]
    pub network_name: Option<String>,
    #[arg(long = "metrics-addr", help = "sets the metrics address (env: METRICS_ADDR)")]
    pub metrics_addr: Option<String>,
}

impl Args {
    fn overrides(&self) -> Overrides {
        use xatu_common::config::env_or_flag;
        Overrides {
            xatu_output_authorization: env_or_flag(
                self.xatu_output_authorization.as_deref(),
                "CANNON_XATU_OUTPUT_AUTHORIZATION",
            ),
            xatu_coordinator_authorization: env_or_flag(
                self.xatu_coordinator_authorization.as_deref(),
                "CANNON_XATU_COORDINATOR_AUTHORIZATION",
            ),
            beacon_node_url: env_or_flag(self.beacon_node_url.as_deref(), "CANNON_BEACON_NODE_URL"),
            beacon_node_authorization_header: env_or_flag(
                self.beacon_node_authorization_header.as_deref(),
                "CANNON_BEACON_NODE_AUTHORIZATION_HEADER",
            ),
            network_name: env_or_flag(self.network_name.as_deref(), "CANNON_NETWORK_NAME"),
            metrics_addr: env_or_flag(self.metrics_addr.as_deref(), "METRICS_ADDR"),
        }
    }

    fn resolve(&self, mut config: Config) -> Result<Config> {
        config.apply_overrides(&self.overrides());
        config.validate()?;
        Ok(config)
    }
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let config: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &config.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    let config = args.resolve(config)?;
    let shutdown = CancellationToken::new();
    tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            tracing::info!("Caught signal: {}", xatu_common::signal::wait().await);
            shutdown.cancel();
        }
    });
    start(config, shutdown, oneshot::channel().0).await?;
    tracing::info!("Xatu cannon exited - cya!");
    Ok(())
}

/// Builds the cannon of a `xatu run` service from its `config` block, with the
/// service `name` as the default name. The returned future sends `ready` once the derivers are running, and runs them
/// until `shutdown` is cancelled; `xatu run` serves its metrics and handles
/// signals.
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
    let _otel = xatu_common::observability::setup(&config.tracing, "xatu-cannon", &version::short())?;
    let mut servers = Vec::new();
    if let Some(addr) = &config.pprof_addr {
        tracing::info!("Serving pprof at {addr}");
        servers.push(xatu_common::pprof::serve(addr).await?);
    }

    let sinks = output::create_sinks(&config.outputs)?;
    let beacon = BeaconNode::new(
        &config.name,
        &config.ethereum.beacon,
        &config.ethereum.block_archive,
        &config.ethereum.override_network_name,
    )?;
    let result = Box::pin(run_derivers(config, sinks, Arc::clone(&beacon), shutdown, ready)).await;
    beacon.stop().await;
    result
}

async fn run_derivers(
    config: Config,
    sinks: Vec<Arc<dyn sinks::Sink>>,
    beacon: Arc<BeaconNode>,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<()> {
    let coordinator = Coordinator::new(&config.coordinator)
        .await
        .context("invalid coordinator config")?;
    serve_metrics(&config.metrics_addr).await?;

    let id = Uuid::new_v4();
    tracing::info!(version = %version::full(), id = %id, "Starting Xatu in cannon mode 💣");

    let drift = Arc::new(AtomicI64::new(0));
    let _ntp = spawn_ntp(config.ntp_server.clone(), Arc::clone(&drift));

    for sink in &sinks {
        sink.start().await?;
    }
    if !config.ethereum.override_network_name.is_empty() {
        tracing::info!(network = %config.ethereum.override_network_name, "Overriding network name");
    }

    let mut tasks = JoinSet::new();
    let startup = {
        let beacon = Arc::clone(&beacon);
        let config = config.clone();
        let sinks = sinks.clone();
        let drift = Arc::clone(&drift);
        async move {
            beacon.start().await?;
            tracing::info!("Internal beacon node is ready, firing up event derivers");
            let output = Arc::new(Output::new(sinks, beacon.network_name().to_string()));
            let ctx = Arc::new(Ctx::new(
                Arc::clone(&beacon),
                client_meta(&config, &beacon, id),
                drift,
            ));
            let execution = if config.derivers.execution.any_enabled() {
                tracing::info!("Execution-layer derivers enabled, firing them up");
                execution::build(&config, &ctx, &coordinator, &beacon)?
            } else {
                Vec::new()
            };
            Ok::<_, anyhow::Error>((
                build_derivers(&config, &ctx, &coordinator, &beacon)
                    .into_iter()
                    .map(|d| (d, Arc::clone(&output)))
                    .collect::<Vec<_>>(),
                execution,
                output,
            ))
        }
    };

    let (derivers, execution_derivers, execution_output) = tokio::select! {
        res = startup => res?,
        () = shutdown.cancelled() => {
            tracing::info!("Shutting down");
            stop_sinks(&sinks).await?;
            return Ok(());
        }
    };
    let stop = CancellationToken::new();
    for (deriver, output) in derivers {
        let stop = stop.clone();
        tasks.spawn(xatu_common::logging::in_task_context(async move {
            let name = deriver.spec.cannon_type.as_str_name();
            if let Err(e) = deriver.run(output, stop).await {
                tracing::error!(
                    deriver = name,
                    error = format!("{e:#}"),
                    "Failed to start deriver"
                );
                return Err(e);
            }
            Ok(())
        }));
    }
    for deriver in execution_derivers {
        let output = Arc::clone(&execution_output);
        let stop = stop.clone();
        tasks.spawn(xatu_common::logging::in_task_context(async move {
            deriver.run(output, stop).await
        }));
    }

    let _ = ready.send(());
    let result = tokio::select! {
        () = shutdown.cancelled() => Ok(()),
        Some(res) = join_failure(&mut tasks) => res,
    };
    tracing::info!("Shutting down");
    steps::drain(&mut tasks, &stop, steps::DRAIN_TIMEOUT).await;
    let stopped = stop_sinks(&sinks).await;
    result?;
    stopped?;
    Ok(())
}

async fn join_failure(tasks: &mut JoinSet<Result<()>>) -> Option<Result<()>> {
    while let Some(res) = tasks.join_next().await {
        match res {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Some(Err(e)),
            Err(e) if e.is_cancelled() => {}
            Err(e) => return Some(Err(e.into())),
        }
    }
    std::future::pending().await
}

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(75);

async fn stop_sinks(sinks: &[Arc<dyn sinks::Sink>]) -> Result<()> {
    Output::new(sinks.to_vec(), String::new())
        .stop(SHUTDOWN_TIMEOUT)
        .await
}

async fn serve_metrics(addr: &str) -> Result<()> {
    if addr.is_empty() {
        return Ok(());
    }
    tracing::info!("Serving metrics at {addr}");
    let listener = xatu_common::net::bind(addr).await?;
    xatu_common::net::serve(listener, xatu_common::metrics::router()).detach();
    Ok(())
}

fn spawn_ntp(server: String, drift: Arc<AtomicI64>) -> DropGuard {
    let stop = CancellationToken::new();
    let running = stop.clone();
    let sync = running.run_until_cancelled_owned(async move {
        loop {
            match ntp::offset(&server, ntp::DEFAULT_TIMEOUT).await {
                Ok(offset) => {
                    let ms = ntp::round_millis(offset);
                    drift.store(ms, Ordering::Relaxed);
                    tracing::info!(drift = ms * 1_000_000, "Updated clock drift");
                }
                Err(e) => tracing::error!(error = %e, "Failed to sync clock drift"),
            }
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    });
    tokio::spawn(xatu_common::logging::in_task_context(sync));
    stop.drop_guard()
}

fn client_meta(config: &Config, beacon: &BeaconNode, id: Uuid) -> ClientMeta {
    let network = beacon.network();
    ClientMeta {
        clock_drift_ms: Some(Int64Value { value: 0 }),
        ethereum: Some(client_meta::Ethereum {
            network: Some(client_meta::ethereum::Network {
                name: network.name.clone(),
                id: network.id,
            }),
            execution: Some(client_meta::ethereum::Execution::default()),
            consensus: Some(client_meta::ethereum::Consensus::default()),
        }),
        labels: config.labels.clone(),
        ..version::client_meta(&config.name, id.to_string(), ModuleName::Cannon)
    }
}

fn build_derivers(
    config: &Config,
    ctx: &Arc<Ctx>,
    coordinator: &Coordinator,
    beacon: &Arc<BeaconNode>,
) -> Vec<Arc<Deriver>> {
    let configs: std::collections::HashMap<&str, DeriverConfig> =
        config.derivers.consensus.all().into_iter().collect();
    DERIVERS
        .iter()
        .filter_map(|spec| {
            let cfg = configs.get(spec.config_key)?;
            let iterator = BackfillingCheckpoint::new(
                spec.cannon_type,
                coordinator.clone(),
                Arc::clone(beacon),
                spec.iterator_look_ahead,
                cfg.iterator.clone(),
            );
            Some(Arc::new(Deriver::new(
                spec,
                cfg.clone(),
                iterator,
                Arc::clone(ctx),
            )))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_apply_before_validation() {
        let args = Args {
            config: PathBuf::new(),
            xatu_output_authorization: None,
            xatu_coordinator_authorization: None,
            beacon_node_url: Some("http://beacon:5052".into()),
            beacon_node_authorization_header: None,
            network_name: None,
            metrics_addr: None,
        };
        let config: Config =
            serde_yaml::from_str("name: test\ncoordinator:\n  address: localhost:8080\n").unwrap();

        let config = args.resolve(config).unwrap();

        assert_eq!(config.ethereum.beacon.address, "http://beacon:5052");
    }

    #[test]
    fn a_zero_or_negative_chunk_size_means_the_default() {
        let config = |chunk_size: i64| -> Config {
            serde_yaml::from_str(&format!(
                "name: test\nethereum:\n  beacon:\n    address: http://beacon:5052\n  execution:\n    address: http://el:8545\ncoordinator:\n  address: localhost:8080\nderivers:\n  execution:\n    logs:\n      enabled: true\n      chunkSize: {chunk_size}\n"
            ))
            .unwrap()
        };

        for (chunk_size, rows_per_event) in [(0, 100), (-5, 100), (37, 37)] {
            let config = config(chunk_size);
            assert!(config.validate().is_ok(), "chunkSize {chunk_size}");
            assert_eq!(config.derivers.execution.logs.rows_per_event(), rows_per_event);
        }
    }
}
