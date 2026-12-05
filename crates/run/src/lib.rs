//! `xatu run`: several services in one process from one config file, all
//! writing to one `ClickHouse` database.

use std::{
    any::Any,
    path::PathBuf,
    pin::Pin,
    sync::{Arc, LazyLock},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use prometheus::CounterVec;
use serde::{Deserialize, Serialize};
use tokio::{sync::oneshot, task::JoinSet, time::Instant};
use tokio_util::sync::CancellationToken;
use tracing::Instrument;

const SERVICE_TYPES: &[&str] = &[
    "server",
    "cannon",
    "sentry",
    "mimicry",
    "relay-monitor",
    "discovery",
];

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    #[arg(
        long,
        default_value = "xatu.yaml",
        help = "config file (default is xatu.yaml)"
    )]
    pub config: PathBuf,
}

/// The `xatu run` config file.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    #[serde(rename = "logging")]
    pub logging_level: String,
    /// Serves the metrics of every service.
    pub metrics_addr: String,
    pub clickhouse: ClickHouseConfig,
    pub services: Vec<ServiceConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            logging_level: "info".into(),
            metrics_addr: ":9090".into(),
            clickhouse: ClickHouseConfig::default(),
            services: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClickHouseConfig {
    /// DSN of the database every service writes to, such as
    /// `clickhouse://default:password@localhost:9000/mainnet`.
    pub dsn: String,
    /// TLS settings for the DSN, used by the migration and every service's
    /// `clickhouse` output.
    pub tls: xatu_clickhouse::config::TlsConfig,
    /// Applies the embedded schema to the DSN's database before any service
    /// starts.
    pub migrate: bool,
    /// `ClickHouse` settings added to every service's INSERTs.
    pub insert_settings: serde_yaml::Mapping,
}

impl Default for ClickHouseConfig {
    fn default() -> Self {
        Self {
            dsn: String::new(),
            tls: xatu_clickhouse::config::TlsConfig::default(),
            migrate: true,
            insert_settings: serde_yaml::Mapping::default(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct ServiceConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub service_type: String,
    /// The same keys as the config file of `xatu <type>`.
    pub config: Option<serde_yaml::Value>,
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        if self.clickhouse.dsn.is_empty() {
            bail!("clickhouse.dsn is required");
        }
        if self.services.is_empty() {
            bail!("at least one service is required");
        }
        let mut names = Vec::new();
        let mut types = Vec::new();
        for service in &self.services {
            if service.name.is_empty() {
                bail!("services[].name is required");
            }
            if names.contains(&service.name.as_str()) {
                bail!("service name {:?} is used more than once", service.name);
            }
            if !SERVICE_TYPES.contains(&service.service_type.as_str()) {
                bail!(
                    "service {:?} has unknown type {:?}",
                    service.name,
                    service.service_type
                );
            }
            if types.contains(&service.service_type.as_str()) {
                bail!("only one {} service is supported", service.service_type);
            }
            names.push(service.name.as_str());
            types.push(service.service_type.as_str());
        }
        Ok(())
    }
}

/// An instance of a service, which ends when the service stops.
pub type Running = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

const STOP_DEADLINE: Duration = Duration::from_secs(300);

const INSTANCE_STOP_TIMEOUT: Duration = Duration::from_secs(10);

const FIRST_RESTART_DELAY: Duration = Duration::from_secs(1);

const MAX_RESTART_DELAY: Duration = Duration::from_secs(60);

const HEALTHY_RUN: Duration = Duration::from_secs(600);

static RESTARTS: LazyLock<CounterVec> = LazyLock::new(|| {
    xatu_common::metrics::counter_vec(
        "xatu_run_service_restarts_total",
        "Number of times a service was started again after it failed",
        &["service"],
    )
});

/// A service that [`supervise`] keeps running.
pub struct Service {
    pub name: String,
    /// Starts a new instance. Called once at startup and again for every
    /// restart, so an instance must not depend on state left by an earlier one.
    pub start: Box<dyn Fn(Instance) -> Running + Send + Sync>,
}

/// What [`supervise`] hands each instance of a service.
pub struct Instance {
    /// Cancelled when the instance should flush its outputs and stop.
    pub shutdown: CancellationToken,
    /// Sent once the instance is up: its config is valid, and it is listening
    /// and connected.
    pub ready: oneshot::Sender<()>,
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let config: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &config.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    run_config(config).await?;
    tracing::info!("Xatu exited - cya!");
    Ok(())
}

/// Applies the `ClickHouse` schema when configured, then runs every service
/// under [`supervise`] until SIGTERM or SIGINT.
pub async fn run_config(config: Config) -> Result<()> {
    config.validate()?;
    if config.clickhouse.migrate {
        xatu_clickhouse::migration::up_with_tls(&config.clickhouse.dsn, &config.clickhouse.tls).await?;
    }
    serve_metrics(config.metrics_addr.clone());
    let services = config
        .services
        .iter()
        .map(|service| configured(&config.clickhouse, service))
        .collect();
    supervise(services, signal()).await
}

/// Starts every service and waits for each to be ready. A service that fails
/// before its first instance is ready fails the run: the other services are
/// stopped and its error is returned.
///
/// Each instance runs as a task in its service's
/// [`service_context`](xatu_common::logging::service_context), which adds
/// `service=<name>` to every line it and the tasks it spawns log. Once an
/// instance has ended, its `shutdown` token is cancelled and its tasks get ten
/// seconds to end before the instance is replaced or counted as stopped.
///
/// Once a service has been ready, an instance that returns an error or panics
/// is replaced by a new one, and the other services keep running. The delay
/// before a restart starts at a second, doubles up to a minute, is shortened
/// by up to a quarter at random, and starts again from a second after an
/// instance has run for ten minutes. An instance that returns `Ok` has stopped
/// on purpose and is not replaced.
///
/// When `shutdown` completes, or every service has stopped, restarts end and
/// every instance is cancelled. The services get five minutes to stop before
/// this returns.
pub async fn supervise(services: Vec<Service>, shutdown: impl Future<Output = ()>) -> Result<()> {
    let stop = CancellationToken::new();
    let mut running = JoinSet::new();
    let mut startups = Vec::new();
    for service in services {
        let (started, startup) = oneshot::channel();
        startups.push(startup);
        running.spawn(keep_running(service, stop.clone(), started));
    }
    let started = futures::future::try_join_all(startups.into_iter().map(|startup| async {
        startup
            .await
            .unwrap_or_else(|_| Err(anyhow!("a service stopped without starting")))
    }));
    let mut shutdown = std::pin::pin!(shutdown);
    let mut shutting_down = false;
    let failure = tokio::select! {
        started = started => started.err(),
        () = &mut shutdown => {
            shutting_down = true;
            None
        }
    };
    if failure.is_none() && !shutting_down {
        tokio::select! {
            () = &mut shutdown => {}
            () = all_stopped(&mut running) => {}
        }
    }
    stop.cancel();
    drain(running).await;
    failure.map_or(Ok(()), Err)
}

async fn keep_running(service: Service, stop: CancellationToken, started: oneshot::Sender<Result<()>>) {
    let name = service.name.as_str();
    let (ready_tx, mut ready) = oneshot::channel();
    let mut instance = start_instance(&service, &stop, ready_tx);
    let ended_first = tokio::select! {
        biased;
        Ok(()) = &mut ready => None,
        ended = &mut instance => Some(ended),
    };
    if ended_first.is_some() && ready.try_recv().is_err() {
        let _ = started.send(ended_first.unwrap_or(Ok(())));
        return;
    }
    let _ = started.send(Ok(()));
    let mut delay = FIRST_RESTART_DELAY;
    let mut attempt = 0_u64;
    let mut began = Instant::now();
    let mut ended = match ended_first {
        Some(ended) => ended,
        None => instance.await,
    };
    loop {
        if stop.is_cancelled() {
            if let Err(e) = ended {
                tracing::error!(
                    service = name,
                    error = format!("{e:#}"),
                    "Service failed while stopping"
                );
            }
            return;
        }
        let Err(e) = ended else {
            return;
        };
        if began.elapsed() >= HEALTHY_RUN {
            delay = FIRST_RESTART_DELAY;
            attempt = 0;
        }
        attempt += 1;
        let wait = delay.mul_f64(rand::random_range(0.75..=1.0));
        tracing::error!(
            service = name,
            error = format!("{e:#}"),
            attempt,
            next_attempt = u64::try_from(wait.as_nanos()).unwrap_or(u64::MAX),
            "Service failed, restarting"
        );
        delay = (delay * 2).min(MAX_RESTART_DELAY);
        if stop.run_until_cancelled(tokio::time::sleep(wait)).await.is_none() {
            return;
        }
        RESTARTS.with_label_values(&[name]).inc();
        began = Instant::now();
        ended = start_instance(&service, &stop, oneshot::channel().0).await;
    }
}

fn start_instance(service: &Service, stop: &CancellationToken, ready: oneshot::Sender<()>) -> Running {
    let shutdown = stop.child_token();
    let (context, stopped) = xatu_common::logging::service_context(&service.name);
    let running = context.in_scope(|| {
        (service.start)(Instance {
            shutdown: shutdown.clone(),
            ready,
        })
    });
    let instance = tokio::spawn(running.instrument(context));
    let name = service.name.clone();
    Box::pin(async move {
        let ended = instance.await;
        shutdown.cancel();
        let _ = tokio::time::timeout(INSTANCE_STOP_TIMEOUT, stopped).await;
        ended.unwrap_or_else(|e| match e.try_into_panic() {
            Ok(panic) => Err(panicked(&name, panic.as_ref())),
            Err(_) => Err(anyhow!("service {name:?} stopped without a result")),
        })
    })
}

async fn all_stopped(running: &mut JoinSet<()>) {
    while running.join_next().await.is_some() {}
}

async fn drain(mut running: JoinSet<()>) {
    if tokio::time::timeout(STOP_DEADLINE, all_stopped(&mut running))
        .await
        .is_err()
    {
        tracing::error!(
            services = running.len(),
            "Services did not stop before the deadline"
        );
    }
}

async fn signal() {
    tracing::info!("Caught signal: {}", xatu_common::signal::wait().await);
}

fn configured(clickhouse: &ClickHouseConfig, service: &ServiceConfig) -> Service {
    let config = Arc::new((clickhouse.clone(), service.clone()));
    Service {
        name: service.name.clone(),
        start: Box::new(move |instance| {
            let config = Arc::clone(&config);
            Box::pin(async move {
                let (clickhouse, service) = &*config;
                new_service(clickhouse, service, instance.shutdown, instance.ready)
                    .with_context(|| format!("creating service {:?}", service.name))?
                    .await
            })
        }),
    }
}

fn panicked(name: &str, panic: &(dyn Any + Send)) -> anyhow::Error {
    let message = panic
        .downcast_ref::<&str>()
        .map(ToString::to_string)
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_default();
    anyhow!("service {name:?} panicked: {message}")
}

fn serve_metrics(addr: String) {
    if addr.is_empty() {
        return;
    }
    xatu_common::net::spawn_server(addr, xatu_common::metrics::router(), |_, e| {
        tracing::error!(error = %e, "Metrics server stopped");
    });
}

/// The `clickhouse` output to the shared database that every service gets
/// ahead of its own outputs. Services that hand over one event at a time ship
/// asynchronously, so their events reach `ClickHouse` in batches.
fn clickhouse_output(
    clickhouse: &ClickHouseConfig,
    metrics_subsystem: &str,
    shipping: &str,
) -> serde_yaml::Value {
    let mut defaults = serde_yaml::Mapping::new();
    defaults.insert(
        "insertSettings".into(),
        serde_yaml::Value::Mapping(clickhouse.insert_settings.clone()),
    );
    let mut config = serde_yaml::Mapping::new();
    config.insert("dsn".into(), clickhouse.dsn.clone().into());
    config.insert(
        "tls".into(),
        serde_yaml::to_value(&clickhouse.tls).unwrap_or_default(),
    );
    config.insert("metricsSubsystem".into(), metrics_subsystem.into());
    config.insert("defaults".into(), serde_yaml::Value::Mapping(defaults));
    let mut output = serde_yaml::Mapping::new();
    output.insert("name".into(), "clickhouse".into());
    output.insert("type".into(), "clickhouse".into());
    output.insert("shippingMethod".into(), shipping.into());
    output.insert("config".into(), serde_yaml::Value::Mapping(config));
    serde_yaml::Value::Mapping(output)
}

#[cfg(any(feature = "cannon", feature = "discovery"))]
/// Keeps a cannon's or discovery's coordinator state in the shared database
/// unless the block sets another coordinator type or `ClickHouse` DSN.
fn clickhouse_coordinator(config: &mut serde_yaml::Value, clickhouse: &ClickHouseConfig) {
    xatu_common::config::set_default(config, &["coordinator", "type"], "clickhouse".into());
    if config["coordinator"]["clickhouse"]["dsn"].is_null() {
        xatu_common::config::set_default(
            config,
            &["coordinator", "clickhouse", "tls"],
            serde_yaml::to_value(&clickhouse.tls).unwrap_or_default(),
        );
        xatu_common::config::set_default(
            config,
            &["coordinator", "clickhouse", "dsn"],
            clickhouse.dsn.clone().into(),
        );
    }
}

fn prepend_output(config: &mut serde_yaml::Value, path: &[&str], output: serde_yaml::Value) {
    xatu_common::config::set_default(config, path, serde_yaml::Value::Sequence(Vec::new()));
    let mut node = config;
    for key in path {
        let Some(next) = node.get_mut(*key) else {
            return;
        };
        node = next;
    }
    if let serde_yaml::Value::Sequence(outputs) = node {
        outputs.insert(0, output);
    }
}

fn new_service(
    clickhouse: &ClickHouseConfig,
    service: &ServiceConfig,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<Running> {
    let mut config = service.config.clone().unwrap_or(serde_yaml::Value::Null);
    let name = service.name.as_str();
    let outputs = |config: &mut serde_yaml::Value, path: &[&str], subsystem: &str, shipping: &str| {
        prepend_output(config, path, clickhouse_output(clickhouse, subsystem, shipping));
    };
    match service.service_type.as_str() {
        #[cfg(feature = "server")]
        "server" => {
            outputs(
                &mut config,
                &["services", "eventIngester", "outputs"],
                "server",
                "sync",
            );
            Ok(Box::pin(xatu_server::service(name, config, shutdown, ready)?))
        }
        #[cfg(feature = "cannon")]
        "cannon" => {
            outputs(&mut config, &["outputs"], "", "sync");
            clickhouse_coordinator(&mut config, clickhouse);
            Ok(Box::pin(xatu_cannon::service(name, config, shutdown, ready)?))
        }
        #[cfg(feature = "sentry")]
        "sentry" => {
            outputs(&mut config, &["outputs"], "sentry", "async");
            Ok(Box::pin(xatu_sentry::service(name, config, shutdown, ready)?))
        }
        #[cfg(feature = "mimicry")]
        "mimicry" => {
            outputs(&mut config, &["outputs"], "mimicry", "async");
            Ok(Box::pin(xatu_mimicry::service(name, config, shutdown, ready)?))
        }
        #[cfg(feature = "relay-monitor")]
        "relay-monitor" => {
            outputs(&mut config, &["outputs"], "relay_monitor", "async");
            Ok(Box::pin(xatu_relay_monitor::service(
                name, config, shutdown, ready,
            )?))
        }
        #[cfg(feature = "discovery")]
        "discovery" => {
            outputs(&mut config, &["outputs"], "discovery", "async");
            clickhouse_coordinator(&mut config, clickhouse);
            Ok(Box::pin(xatu_discovery::service(config, shutdown, ready)?))
        }
        other => {
            let _ = (&mut config, name, outputs, shutdown, ready);
            bail!("service type {other:?} is not built into this binary")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    };

    use tokio::sync::mpsc;
    use tracing_subscriber::layer::SubscriberExt;

    use super::*;

    fn config(yaml: &str) -> Config {
        xatu_common::config::from_value(serde_yaml::from_str(yaml).unwrap()).unwrap()
    }

    #[test]
    fn validation_errors() {
        let cases = [
            (
                "services: [{name: a, type: server}]",
                "clickhouse.dsn is required",
            ),
            ("clickhouse: {dsn: x}", "at least one service is required"),
            (
                "clickhouse: {dsn: x}\nservices: [{type: server}]",
                "services[].name is required",
            ),
            (
                "clickhouse: {dsn: x}\nservices: [{name: a, type: server}, {name: a, type: cannon}]",
                "service name \"a\" is used more than once",
            ),
            (
                "clickhouse: {dsn: x}\nservices: [{name: a, type: consumoor}]",
                "service \"a\" has unknown type \"consumoor\"",
            ),
            (
                "clickhouse: {dsn: x}\nservices: [{name: a, type: sentry}, {name: b, type: sentry}]",
                "only one sentry service is supported",
            ),
        ];
        for (yaml, want) in cases {
            assert_eq!(config(yaml).validate().unwrap_err().to_string(), want, "{yaml}");
        }
    }

    #[test]
    fn the_clickhouse_output_goes_ahead_of_the_service_outputs() {
        let clickhouse =
            config("clickhouse: {dsn: 'clickhouse://h:9000/db', tls: {enabled: true, insecureSkipVerify: true}, insertSettings: {insert_quorum: 0}}")
                .clickhouse;
        let mut block: serde_yaml::Value =
            serde_yaml::from_str("outputs: [{name: own, type: stdout}]").unwrap();
        prepend_output(
            &mut block,
            &["outputs"],
            clickhouse_output(&clickhouse, "sentry", "async"),
        );
        let outputs: Vec<xatu_common::output::Config> =
            serde_yaml::from_value(block["outputs"].clone()).unwrap();
        assert_eq!(
            outputs.iter().map(|o| o.name.as_str()).collect::<Vec<_>>(),
            ["clickhouse", "own"]
        );
        let sink: xatu_clickhouse::sink::SinkConfig =
            xatu_common::output::decode(&outputs[0].config).unwrap();
        assert_eq!(sink.clickhouse.dsn, "clickhouse://h:9000/db");
        assert!(sink.clickhouse.tls.enabled && sink.clickhouse.tls.insecure_skip_verify);
        assert_eq!(sink.metrics_subsystem, "sentry");
        let table = sink.clickhouse.table_config_for("canonical_beacon_block");
        assert_eq!(
            xatu_clickhouse::config::setting_value(&table.insert_settings["insert_quorum"]),
            "0"
        );

        let mut empty = serde_yaml::Value::Null;
        prepend_output(
            &mut empty,
            &["services", "eventIngester", "outputs"],
            clickhouse_output(&clickhouse, "server", "sync"),
        );
        assert_eq!(
            empty["services"]["eventIngester"]["outputs"][0]["shippingMethod"],
            serde_yaml::Value::from("sync")
        );
    }

    #[cfg(any(feature = "cannon", feature = "discovery"))]
    #[test]
    fn coordinators_use_the_shared_database_and_its_tls() {
        let clickhouse =
            config("clickhouse: {dsn: 'clickhouse://h:9440/db', tls: {enabled: true, caFile: /ca.pem}}")
                .clickhouse;
        let mut block = serde_yaml::Value::Null;
        clickhouse_coordinator(&mut block, &clickhouse);
        let want: serde_yaml::Value = serde_yaml::from_str(
            "type: clickhouse\nclickhouse:\n  dsn: 'clickhouse://h:9440/db'\n  tls: {enabled: true, caFile: /ca.pem, certFile: '', keyFile: '', insecureSkipVerify: false}",
        )
        .unwrap();
        assert_eq!(block["coordinator"], want);

        let mut own: serde_yaml::Value =
            serde_yaml::from_str("coordinator: {clickhouse: {dsn: 'clickhouse://other:9000/db'}}").unwrap();
        clickhouse_coordinator(&mut own, &clickhouse);
        assert_eq!(
            own["coordinator"]["clickhouse"],
            serde_yaml::from_str::<serde_yaml::Value>("dsn: 'clickhouse://other:9000/db'").unwrap()
        );

        let mut grpc: serde_yaml::Value = serde_yaml::from_str("coordinator: {type: grpc}").unwrap();
        clickhouse_coordinator(&mut grpc, &clickhouse);
        assert_eq!(grpc["coordinator"]["type"], serde_yaml::Value::from("grpc"));
    }

    fn service(name: &str, start: impl Fn(Instance) -> Running + Send + Sync + 'static) -> Service {
        Service {
            name: name.into(),
            start: Box::new(start),
        }
    }

    #[derive(Clone, Default)]
    struct Sibling {
        starts: Arc<AtomicUsize>,
        flushed: Arc<Mutex<Option<Instant>>>,
    }

    impl Sibling {
        fn service(&self) -> Service {
            let sibling = self.clone();
            service("sibling", move |instance| {
                let sibling = sibling.clone();
                Box::pin(async move {
                    sibling.starts.fetch_add(1, Ordering::SeqCst);
                    let _ = instance.ready.send(());
                    instance.shutdown.cancelled().await;
                    tokio::time::sleep(Duration::from_secs(5)).await;
                    *sibling.flushed.lock().unwrap() = Some(Instant::now());
                    Ok(())
                })
            })
        }

        fn starts(&self) -> usize {
            self.starts.load(Ordering::SeqCst)
        }

        fn flushed(&self) -> Option<Instant> {
            *self.flushed.lock().unwrap()
        }
    }

    fn panicking_after_ready(name: &str, starts: mpsc::UnboundedSender<Instant>) -> Service {
        service(name, move |instance| {
            let starts = starts.clone();
            Box::pin(async move {
                let _ = instance.ready.send(());
                let _ = starts.send(Instant::now());
                panic!("index out of bounds")
            })
        })
    }

    fn logs() -> tracing::subscriber::DefaultGuard {
        tracing::subscriber::set_default(
            tracing_subscriber::registry().with(tracing_subscriber::layer::Identity::new()),
        )
    }

    async fn within_an_hour<T>(future: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(3600), future)
            .await
            .expect("finishes within an hour of paused time")
    }

    fn restarts(service: &str) -> f64 {
        prometheus::gather()
            .iter()
            .filter(|family| family.name() == "xatu_run_service_restarts_total")
            .flat_map(prometheus::proto::MetricFamily::get_metric)
            .filter(|metric| metric.get_label().iter().any(|l| l.value() == service))
            .map(|metric| metric.get_counter().value())
            .sum()
    }

    #[tokio::test(start_paused = true)]
    async fn a_service_that_fails_before_it_is_ready_fails_the_run_after_its_siblings_flush() {
        let _logs = logs();
        let sibling = Sibling::default();
        let starts = Arc::new(AtomicUsize::new(0));
        let failing = {
            let starts = Arc::clone(&starts);
            service("failing", move |_| {
                starts.fetch_add(1, Ordering::SeqCst);
                Box::pin(async { bail!("listen tcp :8080: address already in use") })
            })
        };

        let result = within_an_hour(supervise(
            vec![sibling.service(), failing],
            std::future::pending(),
        ))
        .await;

        assert_eq!(
            result.unwrap_err().to_string(),
            "listen tcp :8080: address already in use"
        );
        assert!(sibling.flushed().is_some());
        assert_eq!(starts.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_service_that_panics_after_it_is_ready_restarts_with_growing_delays_alone() {
        let _logs = logs();
        let sibling = Sibling::default();
        let (starts_tx, mut starts) = mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        let supervisor = tokio::spawn(supervise(
            vec![sibling.service(), panicking_after_ready("panicking", starts_tx)],
            shutdown.clone().cancelled_owned(),
        ));

        let mut at = Vec::new();
        for _ in 0..5 {
            at.push(within_an_hour(starts.recv()).await.unwrap());
        }
        let delays: Vec<Duration> = at.windows(2).map(|w| w[1] - w[0]).collect();
        for (delay, base) in delays.iter().zip([1, 2, 4, 8]) {
            let base = Duration::from_secs(base);
            assert!((base * 3 / 4..=base).contains(delay), "delays {delays:?}");
        }
        assert_eq!(restarts("panicking"), 4.0);
        assert_eq!(sibling.starts(), 1);
        assert_eq!(sibling.flushed(), None);

        shutdown.cancel();
        within_an_hour(supervisor).await.unwrap().unwrap();
    }

    fn failing_with_a_task(
        name: &str,
        task_runs: Duration,
        starts: mpsc::UnboundedSender<Instant>,
    ) -> Service {
        service(name, move |instance| {
            let starts = starts.clone();
            Box::pin(async move {
                let _ = instance.ready.send(());
                let _ = starts.send(Instant::now());
                let shutdown = instance.shutdown;
                tokio::spawn(xatu_common::logging::in_task_context(async move {
                    shutdown.cancelled().await;
                    tokio::time::sleep(task_runs).await;
                }));
                bail!("connection reset")
            })
        })
    }

    async fn first_restart_delay(task_runs: Duration) -> Duration {
        let _logs = logs();
        let (starts_tx, mut starts) = mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        let supervisor = tokio::spawn(supervise(
            vec![failing_with_a_task("failing", task_runs, starts_tx)],
            shutdown.clone().cancelled_owned(),
        ));
        let first = within_an_hour(starts.recv()).await.unwrap();
        let second = within_an_hour(starts.recv()).await.unwrap();
        shutdown.cancel();
        within_an_hour(supervisor).await.unwrap().unwrap();
        second - first
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_instance_is_replaced_once_its_tasks_have_stopped() {
        let delay = first_restart_delay(Duration::from_secs(3)).await;
        let after_the_task = Duration::from_secs(3);
        assert!(
            (after_the_task + FIRST_RESTART_DELAY * 3 / 4..=after_the_task + FIRST_RESTART_DELAY)
                .contains(&delay),
            "{delay:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_task_that_does_not_stop_holds_the_restart_for_ten_seconds() {
        let delay = first_restart_delay(Duration::from_secs(3600)).await;
        let after_the_wait = Duration::from_secs(10);
        assert!(
            (after_the_wait + FIRST_RESTART_DELAY * 3 / 4..=after_the_wait + FIRST_RESTART_DELAY)
                .contains(&delay),
            "{delay:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn shutdown_ends_the_restarts_and_waits_for_the_services_to_flush() {
        let _logs = logs();
        let sibling = Sibling::default();
        let (starts_tx, mut starts) = mpsc::unbounded_channel();
        let shutdown = CancellationToken::new();
        let supervisor = tokio::spawn(supervise(
            vec![sibling.service(), panicking_after_ready("stopping", starts_tx)],
            shutdown.clone().cancelled_owned(),
        ));
        within_an_hour(starts.recv()).await.unwrap();

        shutdown.cancel();
        let signalled = Instant::now();
        within_an_hour(supervisor).await.unwrap().unwrap();

        assert_eq!(sibling.flushed(), Some(signalled + Duration::from_secs(5)));
        assert_eq!(starts.recv().await, None);
        assert_eq!(restarts("stopping"), 0.0);
    }
}
