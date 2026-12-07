mod config;
mod consistency;
mod coordinator;
mod ethereum;
mod monitor;
mod registrations;
mod relay;
#[cfg(test)]
mod testutil;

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
use tokio_util::{sync::CancellationToken, task::AbortOnDropHandle};
use xatu_common::{ntp, output, processor::ShippingMethod, version};
use xatu_ethereum::wallclock::Wallclock;

use crate::{
    config::{Config, Override},
    coordinator::Coordinator,
    ethereum::BeaconNode,
    monitor::Monitor,
    registrations::RegistrationEvent,
    relay::{Params, RelayClient},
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
    let shutdown = CancellationToken::new();
    let (ready, started) = oneshot::channel();
    tokio::spawn(cancel_on_signal(started, shutdown.clone()));
    start(config, shutdown, ready).await?;
    tracing::info!("Xatu relay monitor exited - cya!");
    Ok(())
}

/// Builds the relay monitor of a `xatu run` service from its `config` block,
/// with the service `name` as the default name. The returned future sends
/// `ready` once it is up, and runs it until `shutdown` is cancelled; `xatu run`
/// serves its metrics and handles signals.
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

    let mut servers = Vec::new();
    if !config.metrics_addr.is_empty() {
        servers.push(serve(&config.metrics_addr, "metrics", xatu_common::metrics::router()).await?);
    }
    if let Some(addr) = &config.pprof_addr {
        tracing::info!("Serving pprof at {addr}");
        servers.push(xatu_common::pprof::serve(addr).await?);
    }
    if let Some(addr) = &config.probe_addr {
        servers.push(serve(addr, "probe", axum::Router::new().fallback(|| async { "OK" })).await?);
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
    let _stop_inflight = monitor.inflight.stop_on_drop();

    let tasks = CancellationToken::new();
    let _stop_tasks = tasks.clone().drop_guard();
    let (reg_tx, reg_rx) = mpsc::channel::<RegistrationEvent>(10_000);
    let registration_events = tokio::spawn(xatu_common::logging::in_task_context(
        handle_registration_events(monitor.clone(), reg_rx),
    ));

    start_crons(&monitor, &config.ntp_server, &drift, &tasks);

    if config.registrations_enabled() {
        registrations::start(
            &config.validator_registrations,
            &relays,
            beacon.clone(),
            reg_tx,
            &tasks,
        )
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
    shutdown.cancelled().await;
    tasks.cancel();
    let _ = registration_events.await;
    monitor.inflight.drain().await;
    if let Some(coordinator) = &coordinator {
        coordinator.stop();
    }
    tracing::info!("Flushing sinks");
    let mut errs = Vec::new();
    for sink in &sinks {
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

async fn serve(addr: &str, what: &'static str, app: axum::Router) -> Result<AbortOnDropHandle<()>> {
    tracing::info!("Serving {what} at {addr}");
    let listener = xatu_common::net::bind(addr).await?;
    Ok(xatu_common::net::serve(listener, app))
}

async fn cancel_on_signal(started: oneshot::Receiver<()>, shutdown: CancellationToken) {
    if started.await.is_ok() {
        tracing::info!("Caught signal: {}", xatu_common::signal::wait().await);
        shutdown.cancel();
    }
}

async fn sync_clock_drift(server: &str, drift: &AtomicI64) -> Result<()> {
    let offset = ntp::offset(server, Duration::from_secs(5)).await?;
    let nanos = ntp::round_millis(offset) * 1_000_000;
    drift.store(nanos, Ordering::Relaxed);
    tracing::info!(drift = nanos, "Updated clock drift");
    Ok(())
}

fn start_crons(monitor: &Arc<Monitor>, ntp_server: &str, drift: &Arc<AtomicI64>, cancel: &CancellationToken) {
    {
        let server = ntp_server.to_string();
        let drift = drift.clone();
        let cancel = cancel.clone();
        tokio::spawn(xatu_common::logging::in_task_context(async move {
            ntp::every(CLOCK_DRIFT_INTERVAL, &cancel, || async {
                if let Err(e) = sync_clock_drift(&server, &drift).await {
                    tracing::error!(error = format!("{e:#}"), "Failed to sync clock drift");
                }
            })
            .await;
        }));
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
    tokio::spawn(xatu_common::logging::in_task_context(run_slot_schedule(
        monitor.clone(),
    )));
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
                tokio::spawn(xatu_common::logging::in_task_context(async move {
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
                }));
            }
        }
        if monitor.config.fetch_proposer_payload_delivered() {
            for relay in &monitor.relays {
                let monitor = monitor.clone();
                let relay = relay.clone();
                let end = wallclock.slot_end(slot);
                tokio::spawn(xatu_common::logging::in_task_context(async move {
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
                        .fetch_proposer_payload_delivered(&relay, &params, Some(slot), None)
                        .await
                        .context("failed to get proposer payload delivered")
                    {
                        tracing::error!(
                            error = format!("{e:#}"),
                            "Failed to fetch proposer payload delivered"
                        );
                    }
                }));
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    use axum::{
        Json, Router,
        http::{StatusCode, header::CONTENT_TYPE},
        response::IntoResponse,
        routing::get,
    };
    use xatu_common::output::{Event, Sink};

    use super::*;

    async fn beacon(routes: Router) -> String {
        let spec = Json(serde_json::json!({"data": {"SECONDS_PER_SLOT": "12", "SLOTS_PER_EPOCH": "32"}}));
        let genesis = Json(serde_json::json!({"data": {
            "genesis_time": "0",
            "genesis_validators_root": format!("0x{}", "00".repeat(32)),
            "genesis_fork_version": "0x00000000",
        }}));
        testutil::serve(
            routes
                .route("/eth/v1/config/spec", get(move || async move { spec }))
                .route("/eth/v1/beacon/genesis", get(move || async move { genesis })),
        )
        .await
    }

    static SECOND_SINK_STOPPED: AtomicBool = AtomicBool::new(false);

    struct StopSink {
        fails: bool,
    }

    #[async_trait::async_trait]
    impl Sink for StopSink {
        async fn start(&self) -> Result<()> {
            Ok(())
        }

        async fn stop(&self) -> Result<()> {
            if self.fails {
                bail!("flush failed");
            }
            SECOND_SINK_STOPPED.store(true, Ordering::SeqCst);
            Ok(())
        }

        fn sink_type(&self) -> &'static str {
            "stop_test"
        }

        fn name(&self) -> &'static str {
            if self.fails { "first" } else { "second" }
        }

        async fn handle_new_decorated_events(&self, _: Vec<Event>) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_sink_failing_to_stop_does_not_skip_the_next_one() {
        output::register_sink("stop_test_failing", |_, _| Ok(Arc::new(StopSink { fails: true })));
        output::register_sink("stop_test_ok", |_, _| Ok(Arc::new(StopSink { fails: false })));
        let beacon = beacon(Router::new()).await;
        let config = serde_yaml::from_str(&format!(
            "ntpServer: 127.0.0.1:9
ethereum: {{network: mainnet, beaconNodeUrl: '{beacon}'}}
schedule: {{atSlotTimes: [4s]}}
outputs:
  - {{name: first, type: stop_test_failing}}
  - {{name: second, type: stop_test_ok}}
"
        ))
        .unwrap();
        let shutdown = CancellationToken::new();
        let (ready, started) = oneshot::channel();
        let running = tokio::spawn(service("test", config, shutdown.clone(), ready).unwrap());

        started.await.unwrap();
        shutdown.cancel();
        let result = running.await.unwrap();

        assert!(SECOND_SINK_STOPPED.load(Ordering::SeqCst));
        assert_eq!(result.unwrap_err().to_string(), "sink first: flush failed");
    }

    static HELD_SINK_DROPPED: AtomicBool = AtomicBool::new(false);

    struct HeldSink;

    impl Drop for HeldSink {
        fn drop(&mut self) {
            HELD_SINK_DROPPED.store(true, Ordering::SeqCst);
        }
    }

    #[async_trait::async_trait]
    impl Sink for HeldSink {
        async fn start(&self) -> Result<()> {
            Ok(())
        }

        async fn stop(&self) -> Result<()> {
            Ok(())
        }

        fn sink_type(&self) -> &'static str {
            "held_test"
        }

        fn name(&self) -> &'static str {
            "held"
        }

        async fn handle_new_decorated_events(&self, _: Vec<Event>) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_monitor_that_fails_to_start_stops_its_slot_schedule() {
        output::register_sink("held_test", |_, _| Ok(Arc::new(HeldSink)));
        let beacon = beacon(Router::new()).await;
        let config = serde_yaml::from_str(&format!(
            "ntpServer: 127.0.0.1:9
ethereum: {{network: mainnet, beaconNodeUrl: '{beacon}'}}
schedule: {{atSlotTimes: [4s]}}
validatorRegistrations: {{enabled: true}}
outputs:
  - {{name: held, type: held_test}}
"
        ))
        .unwrap();
        let (ready, _started) = oneshot::channel();

        let err = service("test", config, CancellationToken::new(), ready)
            .unwrap()
            .await
            .unwrap_err();

        assert_eq!(
            err.to_string(),
            "no relays found\nfailed to start validator registration"
        );
        for _ in 0..100 {
            if HELD_SINK_DROPPED.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            HELD_SINK_DROPPED.load(Ordering::SeqCst),
            "a background task still holds the monitor"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_truncated_startup_fetch_of_active_validators_is_retried_while_the_service_keeps_running() {
        output::register_sink("retry_test", |_, _| Ok(Arc::new(testutil::Recorder::default())));
        let fetches = Arc::new(AtomicUsize::new(0));
        let beacon = beacon(Router::new().route(
            "/eth/v1/beacon/states/head/validators",
            get({
                let fetches = fetches.clone();
                move || {
                    let first = fetches.fetch_add(1, Ordering::SeqCst) == 0;
                    async move {
                        if first {
                            (
                                [(CONTENT_TYPE, "application/json")],
                                r#"{"data": [{"index": "0", "bal"#,
                            )
                                .into_response()
                        } else {
                            Json(testutil::active_validators(1)).into_response()
                        }
                    }
                }
            }),
        ))
        .await;
        let lookups = Arc::new(AtomicUsize::new(0));
        let relay = testutil::serve(Router::new().route(
            "/relay/v1/data/validator_registration",
            get({
                let lookups = lookups.clone();
                move || {
                    lookups.fetch_add(1, Ordering::SeqCst);
                    async { StatusCode::NO_CONTENT }
                }
            }),
        ))
        .await;
        let config = serde_yaml::from_str(&format!(
            "ntpServer: 127.0.0.1:9
ethereum: {{network: mainnet, beaconNodeUrl: '{beacon}'}}
schedule: {{atSlotTimes: [4s]}}
fetchProposerPayloadDelivered: false
relays: [{{name: relay, url: '{relay}'}}]
validatorRegistrations: {{enabled: true, targetSweepDuration: 1s, workers: 1}}
outputs:
  - {{name: recorder, type: retry_test}}
"
        ))
        .unwrap();
        let shutdown = CancellationToken::new();
        let (ready, started) = oneshot::channel();
        let running = tokio::spawn(service("test", config, shutdown.clone(), ready).unwrap());

        started.await.unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;

        assert!(!running.is_finished());
        assert!(fetches.load(Ordering::SeqCst) >= 2);
        assert!(lookups.load(Ordering::SeqCst) > 0);
        shutdown.cancel();
        running.await.unwrap().unwrap();
    }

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
