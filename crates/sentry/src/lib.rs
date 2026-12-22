use std::{
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool},
    time::Duration,
};

use anyhow::{Result, anyhow};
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
mod produce_block_v4;
mod schedules;
mod sentry;
mod sse;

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

impl Args {
    fn overrides(&self) -> config::Overrides {
        use xatu_common::config::env_or_flag;
        config::Overrides {
            xatu_output_auth: env_or_flag(self.output_authorization.as_deref(), "AUTHORIZATION"),
            preset: env_or_flag(self.preset.as_deref(), "PRESET"),
            beacon_node_url: env_or_flag(self.beacon_node_url.as_deref(), "BEACON_NODE_URL"),
            metrics_addr: env_or_flag(self.metrics_addr.as_deref(), "METRICS_ADDR"),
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
    if config.execution.enabled && config.execution.head.enabled {
        let outputs = execution::async_head_outputs(&config.outputs);
        if !outputs.is_empty() {
            tracing::warn!(
                module = "sentry",
                outputs = %xatu_common::logging::list(&outputs),
                "Outputs take execution head events but ship them async, so a block they fail to export is not sent again; set shippingMethod: sync on them"
            );
        }
    }

    let mut committees = config.beacon_committees.enabled;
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
    if config.beacon_committees.enabled {
        tracing::info!(
            module = "sentry",
            "Enabling beacon committees as we need to fetch them on interval"
        );
    }
    if config.proposer_duty.enabled {
        tracing::info!(
            module = "sentry",
            "Enabling proposer duties as we need to fetch them on interval"
        );
    }
    let (beacon, duty_rx) =
        beacon::BeaconNode::new(&config.ethereum, committees, config.proposer_duty.enabled)?;

    if output_auth_overridden {
        tracing::info!(module = "sentry", "Overriding output authorization");
    }

    let mut servers = Vec::new();
    if !config.metrics_addr.is_empty() {
        tracing::info!(module = "sentry", "Serving metrics at {}", config.metrics_addr);
        let listener = xatu_common::net::bind(&config.metrics_addr).await?;
        servers.push(xatu_common::net::serve(listener, xatu_common::metrics::router()));
    }
    if let Some(addr) = &config.pprof_addr {
        tracing::info!(module = "sentry", "Serving pprof at {addr}");
        servers.push(xatu_common::pprof::serve(addr).await?);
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
        xatu_common::ntp::every(Duration::from_secs(300), &CancellationToken::new(), || async {
            if let Err(e) = ntp.sync_clock_drift().await {
                tracing::error!(module = "sentry", error = %e, "Failed to sync clock drift");
            }
        })
        .await;
    });

    for sink in &sinks {
        tracing::info!(
            module = "sentry",
            r#type = sink.sink_type(),
            name = sink.name(),
            "Starting sink"
        );
        if let Err(e) = sink
            .start()
            .instrument(xatu_common::log_context!(module = "sentry"))
            .await
        {
            s.abort_producers();
            return Err(e.context("starting sink"));
        }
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
    let result = tokio::select! {
        r = main => r,
        () = shutdown.cancelled() => Ok(()),
    };
    let stopped = match tokio::time::timeout(SHUTDOWN_TIMEOUT, s.shutdown()).await {
        Ok(stopped) => stopped,
        Err(_) => Err(anyhow!("context deadline exceeded")),
    };
    result.and(stopped)
}

async fn cancel_on_signal(started: oneshot::Receiver<()>, shutdown: CancellationToken) {
    if started.await.is_err() {
        return;
    }
    let signal = xatu_common::signal::wait().await;
    tracing::info!(module = "sentry", "Caught signal: {signal}");
    shutdown.cancel();
}

const DEFAULT_SUBSCRIBES_ATTESTATION: bool = true;

const SUMMARY_INTERVAL: Duration = Duration::from_secs(60);

const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(240);

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::*;

    static STOPPED: AtomicBool = AtomicBool::new(false);

    struct Stoppable;

    #[async_trait::async_trait]
    impl xatu_common::output::Sink for Stoppable {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            STOPPED.store(true, Ordering::SeqCst);
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "sentry-stoppable"
        }
        fn name(&self) -> &'static str {
            "stoppable"
        }
        async fn handle_new_decorated_events(&self, _events: Vec<xatu_common::output::Event>) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_start_that_fails_after_the_sinks_started_stops_them() {
        xatu_common::output::register_sink("sentry-stoppable", |_, _| Ok(Arc::new(Stoppable)));
        let genesis_time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 1000;
        let config = config::Config {
            metrics_addr: String::new(),
            ntp_server: String::new(),
            ethereum: config::EthereumConfig {
                beacon_node_address: beacon::tests::mock_beacon(genesis_time).await,
                ..Default::default()
            },
            outputs: vec![xatu_common::output::Config {
                name: "stoppable".to_string(),
                sink_type: "sentry-stoppable".to_string(),
                config: None,
                filter: xatu_common::filter::EventFilterConfig::default(),
                shipping_method: None,
            }],
            ..Default::default()
        };
        let (ready, _started) = oneshot::channel();

        let err = start(config, None, false, CancellationToken::new(), ready)
            .await
            .unwrap_err();

        assert_eq!(
            err.to_string(),
            "Unable to determine Ethereum network. Provide an override network name via ethereum.overrideNetworkName"
        );
        assert!(STOPPED.load(Ordering::SeqCst), "the sink was not stopped");
    }

    static UNSTARTABLE_DROPPED: AtomicBool = AtomicBool::new(false);

    struct Unstartable;

    impl Drop for Unstartable {
        fn drop(&mut self) {
            UNSTARTABLE_DROPPED.store(true, Ordering::SeqCst);
        }
    }

    #[async_trait::async_trait]
    impl xatu_common::output::Sink for Unstartable {
        async fn start(&self) -> Result<()> {
            Err(anyhow!("connection refused"))
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "sentry-unstartable"
        }
        fn name(&self) -> &'static str {
            "unstartable"
        }
        async fn handle_new_decorated_events(&self, _events: Vec<xatu_common::output::Event>) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_sink_that_does_not_start_stops_the_background_tasks() {
        xatu_common::output::register_sink("sentry-unstartable", |_, _| Ok(Arc::new(Unstartable)));
        let config = config::Config {
            metrics_addr: String::new(),
            ntp_server: String::new(),
            ethereum: config::EthereumConfig {
                beacon_node_address: "http://127.0.0.1:1".to_string(),
                ..Default::default()
            },
            outputs: vec![xatu_common::output::Config {
                name: "unstartable".to_string(),
                sink_type: "sentry-unstartable".to_string(),
                config: None,
                filter: xatu_common::filter::EventFilterConfig::default(),
                shipping_method: None,
            }],
            ..Default::default()
        };
        let (ready, _started) = oneshot::channel();

        let err = start(config, None, false, CancellationToken::new(), ready)
            .await
            .unwrap_err();

        assert_eq!(format!("{err:#}"), "starting sink: connection refused");
        for _ in 0..100 {
            if UNSTARTABLE_DROPPED.load(Ordering::SeqCst) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            UNSTARTABLE_DROPPED.load(Ordering::SeqCst),
            "a background task still holds the sentry"
        );
    }
}
