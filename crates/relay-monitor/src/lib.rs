mod config;
mod consistency;
mod coordinator;
mod ethereum;
mod monitor;
mod registrations;
mod relay;
#[cfg(test)]
mod testutil;
mod wallclock;

use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, anyhow, bail};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;
use xatu_common::{output, processor::ShippingMethod, version};

use crate::{
    config::{Config, Override},
    coordinator::Coordinator,
    ethereum::BeaconNode,
    monitor::Monitor,
    registrations::RegistrationEvent,
    relay::{Params, RelayClient},
    wallclock::Wallclock,
};

pub(crate) const NAMESPACE: &str = "xatu_relay_monitor";

const MAX_CLOCK_DRIFT: Duration = Duration::from_secs(300);
const CLOCK_DRIFT_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    /// config file (default is relay-monitor.yaml)
    #[arg(long, default_value = "relay-monitor.yaml")]
    pub config: PathBuf,
    /// metrics address (env: `METRICS_ADDR`). If set, overrides the metrics address in the config file.
    #[arg(long = "metrics-addr")]
    pub metrics_addr: Option<String>,
}

fn overrides(args: &Args, env_metrics_addr: Option<String>) -> Override {
    Override {
        metrics_addr: env_metrics_addr
            .filter(|v| !v.is_empty())
            .or_else(|| args.metrics_addr.clone().filter(|v| !v.is_empty())),
    }
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let mut config = Config::load(&args.config)?;
    xatu_common::logging::init(&log, &config.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    config.validate()?;
    config.apply_overrides(&overrides(&args, std::env::var("METRICS_ADDR").ok()));
    start(config, CancellationToken::new(), oneshot::channel().0).await?;
    tracing::info!("Xatu relay monitor exited - cya!");
    Ok(())
}

/// Builds the relay monitor of a `xatu run` service from its `config` block,
/// with the service `name` as the default name. The returned future sends
/// `ready` once it is up, and runs it until a shutdown signal or until
/// `shutdown` is cancelled; `xatu run` serves its metrics.
pub fn service(
    name: &str,
    mut config: serde_yaml::Value,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<impl Future<Output = Result<()>> + use<>> {
    xatu_common::config::set_default(&mut config, &["name"], name.into());
    let mut config: Config = xatu_common::config::from_value(config)?;
    config.apply_defaults();
    config.metrics_addr.clear();
    config.validate()?;
    Ok(start(config, shutdown, ready))
}

async fn start(config: Config, shutdown: CancellationToken, ready: oneshot::Sender<()>) -> Result<()> {
    let _otel = xatu_common::observability::setup(&config.tracing, "xatu-relay-monitor", &version::short())?;

    let sinks = output::new_sinks(&config.outputs, ShippingMethod::Async)?;
    let beacon = Arc::new(BeaconNode::new(&config.ethereum).context("failed to create ethereum client")?);
    let http = RelayClient::http_client()?;
    let relays = config
        .relays
        .iter()
        .map(|r| RelayClient::new(r, &config.ethereum.network, http.clone()).map(Arc::new))
        .collect::<Result<Vec<_>>>()
        .context("failed to create relay client")?;
    let coordinator = config
        .coordinator
        .as_ref()
        .map(Coordinator::new)
        .transpose()
        .context("failed to create coordinator client")?;
    let id = uuid::Uuid::new_v4().to_string();

    if !config.metrics_addr.is_empty() {
        serve(
            config.metrics_addr.clone(),
            "metrics",
            xatu_common::metrics::router(),
        );
    }
    if let Some(addr) = &config.pprof_addr {
        tracing::info!("Serving pprof at {addr}");
        xatu_common::pprof::serve(addr).await?;
    }
    if let Some(addr) = &config.probe_addr {
        serve(
            addr.clone(),
            "probe",
            axum::Router::new().fallback(|| async { "OK" }),
        );
    }

    tracing::info!(version = %version::full(), id = %id, "Starting Xatu in relay monitor mode");

    let drift = Arc::new(AtomicI64::new(0));
    if let Err(e) = sync_clock_drift(&config.ntp_server, &drift).await {
        tracing::warn!(error = format!("{e:#}"), "Failed to sync clock drift");
    }
    let current_drift = drift.load(Ordering::Relaxed);
    if current_drift != 0 {
        tracing::info!(drift = current_drift, "Clock drift detected");
        if current_drift.unsigned_abs() > MAX_CLOCK_DRIFT.as_nanos() as u64 {
            bail!("Clock drift is too high, exiting");
        }
    }

    for sink in &sinks {
        sink.start().await?;
    }

    let wallclock = beacon
        .start()
        .await
        .map_err(|e| anyhow!("{e:#}\nfailed to start ethereum beacon node client"))?;

    let monitor = Arc::new(Monitor::new(
        config.clone(),
        id,
        wallclock.clone(),
        relays.clone(),
        sinks.clone(),
        drift.clone(),
    ));

    let tasks = CancellationToken::new();
    let _stop_tasks = tasks.clone().drop_guard();
    let (reg_tx, reg_rx) = mpsc::channel::<RegistrationEvent>(10_000);
    let registration_events = tokio::spawn(handle_registration_events(monitor.clone(), reg_rx));

    start_crons(&monitor, &config.ntp_server, &drift, &tasks);

    if config.registrations_enabled() {
        registrations::start(
            &config.validator_registrations,
            &relays,
            beacon.clone(),
            reg_tx,
            &tasks,
        )
        .await
        .map_err(|e| anyhow!("{e:#}\nfailed to start validator registration"))?;
    } else {
        drop(reg_tx);
    }

    if let Some(coordinator) = &coordinator
        && let Err(e) = consistency::start(&monitor, coordinator)
    {
        tracing::error!(error = %e, "Failed to start consistency processes");
    }

    let _ = ready.send(());
    tokio::select! {
        signal = wait_for_signal() => tracing::info!("Caught signal: {signal}"),
        () = shutdown.cancelled() => {}
    }
    tasks.cancel();
    let _ = registration_events.await;
    monitor.inflight.drain().await;
    if let Some(coordinator) = &coordinator {
        coordinator.stop();
    }
    tracing::info!("Flushing sinks");
    for sink in &sinks {
        sink.stop().await?;
    }
    Ok(())
}

fn listen_error(addr: &str, e: &std::io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    let text: String = chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect());
    format!("listen tcp {addr}: bind: {text}")
}

fn serve(addr: String, what: &'static str, app: axum::Router) {
    tokio::spawn(async move {
        tracing::info!("Serving {what} at {addr}");
        let listener = match tokio::net::TcpListener::bind(xatu_common::metrics::normalize_addr(&addr)).await
        {
            Ok(l) => l,
            Err(e) => xatu_common::logging::fatal(&listen_error(&addr, &e)),
        };
        if let Err(e) = axum::serve(listener, app).await {
            xatu_common::logging::fatal(&e.to_string());
        }
    });
}

async fn wait_for_signal() -> &'static str {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let Ok(mut term) = signal(SignalKind::terminate()) else {
            let _ = tokio::signal::ctrl_c().await;
            return "interrupt";
        };
        tokio::select! {
            _ = tokio::signal::ctrl_c() => "interrupt",
            _ = term.recv() => "terminated",
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        "interrupt"
    }
}

async fn sync_clock_drift(server: &str, drift: &AtomicI64) -> Result<()> {
    let mut client = rsntp::AsyncSntpClient::new();
    client.set_timeout(Duration::from_secs(5));
    let result = client.synchronize(server).await?;
    let offset = result.clock_offset();
    let nanos = (offset.as_secs_f64() * 1000.0).round() as i64 * 1_000_000;
    drift.store(nanos, Ordering::Relaxed);
    tracing::info!(drift = nanos, "Updated clock drift");
    Ok(())
}

fn start_crons(monitor: &Arc<Monitor>, ntp_server: &str, drift: &Arc<AtomicI64>, cancel: &CancellationToken) {
    {
        let server = ntp_server.to_string();
        let drift = drift.clone();
        let cancel = cancel.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(CLOCK_DRIFT_INTERVAL);
            loop {
                if cancel.run_until_cancelled(ticker.tick()).await.is_none() {
                    return;
                }
                if let Err(e) = sync_clock_drift(&server, &drift).await {
                    tracing::error!(error = format!("{e:#}"), "Failed to sync clock drift");
                }
            }
        });
    }
    for offset in &monitor.config.schedule.at_slot_times {
        for relay in &monitor.relays {
            tracing::debug!(
                proccer = "at_slot_time",
                slot_time = xatu_common::duration::format(*offset),
                relay = relay.name(),
                "Scheduling bid trace fetching at slot time"
            );
        }
    }
    if !monitor.config.fetch_proposer_payload_delivered() {
        tracing::warn!("Proposer payload delivered fetching is disabled");
    }
    tokio::spawn(run_slot_schedule(monitor.clone()));
}

async fn run_slot_schedule(monitor: Arc<Monitor>) {
    let wallclock: Arc<Wallclock> = monitor.wallclock.clone();
    let mut last = wallclock.current_slot();
    loop {
        tokio::select! {
            () = tokio::time::sleep(wallclock.duration_to_next_slot()) => {}
            () = monitor.inflight.stopped() => return,
        }
        let slot = wallclock.current_slot();
        if slot == last {
            continue;
        }
        last = slot;
        for offset in monitor.config.schedule.at_slot_times.clone() {
            for relay in &monitor.relays {
                let monitor = monitor.clone();
                let relay = relay.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        () = tokio::time::sleep(offset) => {}
                        () = monitor.inflight.stopped() => return,
                    }
                    let Some(_fetching) = monitor.inflight.begin() else {
                        return;
                    };
                    let params = Params::from([("slot", slot.to_string()), ("limit", "500".to_string())]);
                    if let Err(e) = monitor
                        .fetch_bid_traces(&relay, &params, Some(slot))
                        .await
                        .context("failed to get bids")
                    {
                        tracing::error!(
                            error = format!("{e:#}"),
                            proccer = "at_slot_time",
                            slot_time = xatu_common::duration::format(offset),
                            slot,
                            relay = relay.name(),
                            "Failed to fetch bid traces"
                        );
                    }
                });
            }
        }
        if monitor.config.fetch_proposer_payload_delivered() {
            for relay in &monitor.relays {
                let monitor = monitor.clone();
                let relay = relay.clone();
                let end = wallclock.slot_end(slot);
                tokio::spawn(async move {
                    let wait = end.duration_since(SystemTime::now()).unwrap_or_default();
                    tokio::select! {
                        () = tokio::time::sleep(wait) => {}
                        () = monitor.inflight.stopped() => return,
                    }
                    let Some(_fetching) = monitor.inflight.begin() else {
                        return;
                    };
                    let params = Params::from([("slot", slot.to_string())]);
                    if let Err(e) = monitor
                        .fetch_proposer_payload_delivered(&relay, &params, Some(slot))
                        .await
                        .context("failed to get proposer payload delivered")
                    {
                        tracing::error!(
                            error = format!("{e:#}"),
                            "Failed to fetch proposer payload delivered"
                        );
                    }
                });
            }
        }
    }
}

async fn handle_registration_events(monitor: Arc<Monitor>, mut rx: mpsc::Receiver<RegistrationEvent>) {
    while let Some(ev) = rx.recv().await {
        let event = monitor.validator_registration_event(&ev.validator, &ev.relay, ev.registration);
        monitor
            .publish(
                xatu_proto::xatu::event::Name::MevRelayValidatorRegistration,
                vec![Arc::new(event)],
            )
            .await;
    }
}

/// Effective config after defaults, plus keys the YAML set that the config
/// ignores.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config = Config::load(path)?;
    let mut effective = serde_json::to_value(&config)?;
    effective["outputs"] = xatu_common::parity::outputs(&config.outputs)?;
    Ok((effective, ignored))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_addr_env_wins_over_flag() {
        let args = |flag: Option<&str>| Args {
            config: PathBuf::from("x"),
            metrics_addr: flag.map(Into::into),
        };
        let addr = |flag, env: Option<&str>| overrides(&args(flag), env.map(Into::into)).metrics_addr;
        assert_eq!(addr(Some(":1"), Some(":2")).as_deref(), Some(":2"));
        assert_eq!(addr(Some(":1"), Some("")).as_deref(), Some(":1"));
        assert_eq!(addr(Some(":1"), None).as_deref(), Some(":1"));
        assert_eq!(addr(None, Some(":2")).as_deref(), Some(":2"));
        assert_eq!(addr(Some(""), None), None);
    }
}
