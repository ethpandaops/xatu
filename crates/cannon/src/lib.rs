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
use xatu_common::{output as sinks, version};
use xatu_proto::{
    pbjson_types::Int64Value,
    xatu::{CannonType, ClientMeta, ModuleName, client_meta},
};

pub use config::Config;

use crate::{
    beacon::BeaconNode,
    config::{DeriverConfig, Overrides},
    coordinator::Coordinator,
    derivers::{Deriver, Kind},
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

fn flag_or_env(flag: Option<&String>, env: &str) -> Option<String> {
    let value = std::env::var(env)
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| flag.cloned())?;
    (!value.is_empty()).then_some(value)
}

impl Args {
    fn overrides(&self) -> Overrides {
        Overrides {
            xatu_output_authorization: flag_or_env(
                self.xatu_output_authorization.as_ref(),
                "CANNON_XATU_OUTPUT_AUTHORIZATION",
            ),
            xatu_coordinator_authorization: flag_or_env(
                self.xatu_coordinator_authorization.as_ref(),
                "CANNON_XATU_COORDINATOR_AUTHORIZATION",
            ),
            beacon_node_url: flag_or_env(self.beacon_node_url.as_ref(), "CANNON_BEACON_NODE_URL"),
            beacon_node_authorization_header: flag_or_env(
                self.beacon_node_authorization_header.as_ref(),
                "CANNON_BEACON_NODE_AUTHORIZATION_HEADER",
            ),
            network_name: flag_or_env(self.network_name.as_ref(), "CANNON_NETWORK_NAME"),
            metrics_addr: flag_or_env(self.metrics_addr.as_ref(), "METRICS_ADDR"),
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
    start(config, CancellationToken::new(), oneshot::channel().0).await?;
    tracing::info!("Xatu cannon exited - cya!");
    Ok(())
}

/// Builds the cannon of a `xatu run` service from its `config` block, with the
/// service `name` as the default name and deriver positions kept in
/// `ClickHouse` at `dsn` unless the block sets another coordinator. The
/// returned future sends `ready` once the derivers are running, and runs them
/// until a shutdown signal or until `shutdown` is cancelled; `xatu run` serves
/// its metrics.
pub fn service(
    name: &str,
    dsn: &str,
    mut config: serde_yaml::Value,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<impl Future<Output = Result<()>> + use<>> {
    xatu_common::config::set_default(&mut config, &["name"], name.into());
    xatu_common::config::set_default(
        &mut config,
        &["coordinator", "type"],
        config::COORDINATOR_TYPE_CLICKHOUSE.into(),
    );
    xatu_common::config::set_default(&mut config, &["coordinator", "clickhouse", "dsn"], dsn.into());
    let mut config: Config = xatu_common::config::from_value(config)?;
    config.metrics_addr.clear();
    config.validate()?;
    Ok(start(config, shutdown, ready))
}

async fn start(config: Config, shutdown: CancellationToken, ready: oneshot::Sender<()>) -> Result<()> {
    let _otel = xatu_common::observability::setup(&config.tracing, "xatu-cannon", &version::short())?;
    if let Some(addr) = &config.pprof_addr {
        tracing::info!("Serving pprof at {addr}");
        xatu_common::pprof::serve(addr).await?;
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
    serve_metrics(&config.metrics_addr);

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
                execution::build(&config, &ctx, &coordinator, &beacon)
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
        () = shutdown_signal(&shutdown) => {
            tracing::info!("Shutting down");
            stop_sinks(&sinks).await?;
            return Ok(());
        }
    };
    let stop = CancellationToken::new();
    for (deriver, output) in derivers {
        let stop = stop.clone();
        tasks.spawn(async move {
            let name = deriver.cannon_type.as_str_name();
            if let Err(e) = deriver.run(output, stop).await {
                tracing::error!(
                    deriver = name,
                    error = format!("{e:#}"),
                    "Failed to start deriver"
                );
                return Err(e);
            }
            Ok(())
        });
    }
    for deriver in execution_derivers {
        let output = Arc::clone(&execution_output);
        let stop = stop.clone();
        tasks.spawn(async move { deriver.run(output, stop).await });
    }

    let _ = ready.send(());
    let result = tokio::select! {
        () = shutdown_signal(&shutdown) => Ok(()),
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

async fn shutdown_signal(shutdown: &CancellationToken) {
    tokio::select! {
        () = signal() => {}
        () = shutdown.cancelled() => {}
    }
}

async fn signal() {
    #[cfg(unix)]
    {
        let term = async {
            match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                Ok(mut s) => {
                    s.recv().await;
                }
                Err(_) => std::future::pending::<()>().await,
            }
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => tracing::info!("Caught signal: interrupt"),
            () = term => tracing::info!("Caught signal: terminated"),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        tracing::info!("Caught signal: interrupt");
    }
}

fn serve_metrics(addr: &str) {
    if addr.is_empty() {
        return;
    }
    tracing::info!("Serving metrics at {addr}");
    let listen = xatu_common::metrics::normalize_addr(addr);
    let addr = addr.to_string();
    tokio::spawn(async move {
        let listener = match tokio::net::TcpListener::bind(&listen).await {
            Ok(l) => l,
            Err(e) => xatu_common::logging::fatal(&format!("listen tcp {addr}: bind: {}", os_error_text(&e))),
        };
        if let Err(e) = axum::serve(listener, xatu_common::metrics::router()).await {
            xatu_common::logging::fatal(&e.to_string());
        }
    });
}

fn os_error_text(e: &std::io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

fn spawn_ntp(server: String, drift: Arc<AtomicI64>) -> DropGuard {
    let stop = CancellationToken::new();
    let running = stop.clone();
    tokio::spawn(running.run_until_cancelled_owned(async move {
        let client = rsntp::AsyncSntpClient::new();
        loop {
            match client.synchronize(server.as_str()).await {
                Ok(res) => {
                    let offset = res.clock_offset().as_secs_f64();
                    let ms = (offset * 1000.0).round() as i64;
                    drift.store(ms, Ordering::Relaxed);
                    tracing::info!(drift = ms * 1_000_000, "Updated clock drift");
                }
                Err(e) => tracing::error!(error = %e, "Failed to sync clock drift"),
            }
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    }));
    stop.drop_guard()
}

fn client_meta(config: &Config, beacon: &BeaconNode, id: Uuid) -> ClientMeta {
    let network = beacon.network();
    ClientMeta {
        name: config.name.clone(),
        version: version::short(),
        id: id.to_string(),
        implementation: version::IMPLEMENTATION.to_string(),
        os: version::os().to_string(),
        clock_drift_ms: Some(Int64Value { value: 0 }),
        module_name: ModuleName::Cannon as i32,
        ethereum: Some(client_meta::Ethereum {
            network: Some(client_meta::ethereum::Network {
                name: network.name.clone(),
                id: network.id,
            }),
            execution: Some(client_meta::ethereum::Execution::default()),
            consensus: Some(client_meta::ethereum::Consensus::default()),
        }),
        labels: config.labels.clone(),
        ..Default::default()
    }
}

fn build_derivers(
    config: &Config,
    ctx: &Arc<Ctx>,
    coordinator: &Coordinator,
    beacon: &Arc<BeaconNode>,
) -> Vec<Arc<Deriver>> {
    use CannonType as T;
    use Kind as K;
    let configs: std::collections::HashMap<&str, DeriverConfig> =
        config.derivers.consensus.all().into_iter().collect();
    let specs: Vec<(&'static str, K, T, &'static str, u64)> = vec![
        (
            "attesterSlashing",
            K::AttesterSlashing,
            T::BeaconApiEthV2BeaconBlockAttesterSlashing,
            "phase0",
            3,
        ),
        (
            "proposerSlashing",
            K::ProposerSlashing,
            T::BeaconApiEthV2BeaconBlockProposerSlashing,
            "phase0",
            3,
        ),
        (
            "voluntaryExit",
            K::VoluntaryExit,
            T::BeaconApiEthV2BeaconBlockVoluntaryExit,
            "phase0",
            3,
        ),
        (
            "deposit",
            K::Deposit,
            T::BeaconApiEthV2BeaconBlockDeposit,
            "phase0",
            3,
        ),
        (
            "blsToExecutionChange",
            K::BlsToExecutionChange,
            T::BeaconApiEthV2BeaconBlockBlsToExecutionChange,
            "capella",
            3,
        ),
        (
            "executionTransaction",
            K::ExecutionTransaction,
            T::BeaconApiEthV2BeaconBlockExecutionTransaction,
            "bellatrix",
            3,
        ),
        (
            "withdrawal",
            K::Withdrawal,
            T::BeaconApiEthV2BeaconBlockWithdrawal,
            "capella",
            3,
        ),
        (
            "beaconBlock",
            K::BeaconBlock,
            T::BeaconApiEthV2BeaconBlock,
            "phase0",
            3,
        ),
        (
            "beaconBlobSidecar",
            K::BlobSidecar,
            T::BeaconApiEthV1BeaconBlobSidecar,
            "deneb",
            3,
        ),
        (
            "proposerDuty",
            K::ProposerDuty,
            T::BeaconApiEthV1ProposerDuty,
            "phase0",
            3,
        ),
        (
            "elaboratedAttestation",
            K::ElaboratedAttestation,
            T::BeaconApiEthV2BeaconBlockElaboratedAttestation,
            "phase0",
            3,
        ),
        (
            "beaconValidators",
            K::BeaconValidators,
            T::BeaconApiEthV1BeaconValidators,
            "phase0",
            2,
        ),
        (
            "beaconCommittee",
            K::BeaconCommittee,
            T::BeaconApiEthV1BeaconCommittee,
            "phase0",
            2,
        ),
        (
            "beaconSyncCommittee",
            K::BeaconSyncCommittee,
            T::BeaconApiEthV1BeaconSyncCommittee,
            "altair",
            3,
        ),
        (
            "beaconBlockSyncAggregate",
            K::SyncAggregate,
            T::BeaconApiEthV2BeaconBlockSyncAggregate,
            "altair",
            3,
        ),
        (
            "beaconBlockGraffiti",
            K::Graffiti,
            T::BeaconApiEthV2BeaconBlockGraffiti,
            "phase0",
            3,
        ),
        (
            "executionRequestDeposit",
            K::ExecutionRequestDeposit,
            T::BeaconApiEthV2BeaconBlockExecutionRequestDeposit,
            "electra",
            3,
        ),
        (
            "executionRequestWithdrawal",
            K::ExecutionRequestWithdrawal,
            T::BeaconApiEthV2BeaconBlockExecutionRequestWithdrawal,
            "electra",
            3,
        ),
        (
            "executionRequestConsolidation",
            K::ExecutionRequestConsolidation,
            T::BeaconApiEthV2BeaconBlockExecutionRequestConsolidation,
            "electra",
            3,
        ),
        (
            "blockReward",
            K::BlockReward,
            T::BeaconApiEthV1BeaconBlockReward,
            "altair",
            3,
        ),
        (
            "attestationReward",
            K::AttestationReward,
            T::BeaconApiEthV1BeaconAttestationReward,
            "altair",
            2,
        ),
        (
            "phase0Reward",
            K::Phase0Reward,
            T::BeaconApiEthV1BeaconPhase0Reward,
            "phase0",
            2,
        ),
        (
            "syncCommitteeReward",
            K::SyncCommitteeReward,
            T::BeaconApiEthV1BeaconSyncCommitteeReward,
            "altair",
            2,
        ),
        (
            "randao",
            K::Randao,
            T::BeaconApiEthV1BeaconStateRandao,
            "phase0",
            3,
        ),
        (
            "finalityCheckpoint",
            K::FinalityCheckpoint,
            T::BeaconApiEthV1BeaconStateFinalityCheckpoint,
            "phase0",
            3,
        ),
        (
            "beaconStatePendingDeposit",
            K::PendingDeposit,
            T::BeaconApiEthV1BeaconStatePendingDeposit,
            "electra",
            2,
        ),
        (
            "beaconStatePendingPartialWithdrawal",
            K::PendingPartialWithdrawal,
            T::BeaconApiEthV1BeaconStatePendingPartialWithdrawal,
            "electra",
            2,
        ),
        (
            "beaconStatePendingConsolidation",
            K::PendingConsolidation,
            T::BeaconApiEthV1BeaconStatePendingConsolidation,
            "electra",
            2,
        ),
        (
            "beaconStatePtcMember",
            K::PtcMember,
            T::BeaconApiEthV1BeaconStatePtcMember,
            "gloas",
            2,
        ),
        (
            "beaconStateBuilder",
            K::StateBuilder,
            T::BeaconApiEthV1BeaconStateBuilder,
            "gloas",
            2,
        ),
        (
            "beaconStateBuilderPendingPayment",
            K::BuilderPendingPayment,
            T::BeaconApiEthV1BeaconStateBuilderPendingPayment,
            "gloas",
            2,
        ),
        (
            "beaconStateBuilderPendingWithdrawal",
            K::BuilderPendingWithdrawal,
            T::BeaconApiEthV1BeaconStateBuilderPendingWithdrawal,
            "gloas",
            2,
        ),
        (
            "beaconStateExecutionPayloadAvailability",
            K::PayloadAvailability,
            T::BeaconApiEthV1BeaconStateExecutionPayloadAvailability,
            "gloas",
            2,
        ),
        (
            "blockAccessList",
            K::BlockAccessList,
            T::BeaconApiEthV2BeaconBlockAccessList,
            "gloas",
            3,
        ),
        (
            "payloadAttestation",
            K::PayloadAttestation,
            T::BeaconApiEthV2BeaconBlockPayloadAttestation,
            "gloas",
            3,
        ),
        (
            "executionPayloadBid",
            K::ExecutionPayloadBid,
            T::BeaconApiEthV2BeaconBlockExecutionPayloadBid,
            "gloas",
            3,
        ),
        (
            "executionRequestBuilderDeposit",
            K::BuilderDeposit,
            T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderDeposit,
            "gloas",
            3,
        ),
        (
            "executionRequestBuilderExit",
            K::BuilderExit,
            T::BeaconApiEthV2BeaconBlockExecutionRequestBuilderExit,
            "gloas",
            3,
        ),
        (
            "blockAccessListSummary",
            K::BlockAccessListSummary,
            T::BeaconApiEthV2BeaconBlockAccessListSummary,
            "gloas",
            3,
        ),
    ];
    specs
        .into_iter()
        .filter_map(|(name, kind, typ, fork, look_ahead)| {
            let cfg = configs.get(name)?;
            let iterator = BackfillingCheckpoint::new(
                typ,
                coordinator.clone(),
                Arc::clone(beacon),
                look_ahead,
                cfg.iterator.clone(),
            );
            Some(Arc::new(Deriver::new(
                kind,
                typ,
                fork,
                cfg.clone(),
                iterator,
                Arc::clone(ctx),
            )))
        })
        .collect()
}

/// Effective config after defaults, plus keys the YAML set that the config
/// ignores.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config: Config = xatu_common::config::load(path)?;
    let mut effective = serde_json::to_value(&config)?;
    effective["outputs"] = xatu_common::parity::outputs(&config.outputs)?;
    Ok((effective, ignored))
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
    fn an_enabled_execution_deriver_needs_a_positive_chunk_size() {
        let config: Config = serde_yaml::from_str(
            "name: test\nethereum:\n  beacon:\n    address: http://beacon:5052\n  execution:\n    address: http://el:8545\ncoordinator:\n  address: localhost:8080\nderivers:\n  execution:\n    logs:\n      enabled: true\n      chunkSize: 0\n",
        )
        .unwrap();

        let err = config.validate().err().map(|e| e.to_string());

        assert_eq!(
            err.as_deref(),
            Some("invalid derivers config: execution.logs: chunkSize must be at least 1, got 0")
        );
    }
}
