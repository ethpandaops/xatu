//! `xatu run`: several services in one process from one config file, all
//! writing to one `ClickHouse` database.

use std::{any::Any, panic::AssertUnwindSafe, path::PathBuf, pin::Pin, time::Duration};

use anyhow::{Context, Result, anyhow, bail};
use futures::FutureExt;
use serde::{Deserialize, Serialize};
use tokio::{sync::oneshot, task::JoinSet};
use tokio_util::sync::CancellationToken;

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

type Service = Pin<Box<dyn Future<Output = Result<()>>>>;

type NewService = Box<dyn FnOnce(CancellationToken) -> Result<Service> + Send>;

const STOP_DEADLINE: Duration = Duration::from_secs(300);

const RUNTIME_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(10);

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let config: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &config.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    run_config(config).await?;
    tracing::info!("Xatu exited - cya!");
    Ok(())
}

/// Applies the `ClickHouse` schema when configured, then starts every service.
/// Returns `Ok` once every service has stopped. When a service returns an
/// error or panics, the other services are shut down as on a signal, which
/// flushes their outputs, and the first failure is returned once they have
/// stopped, or after five minutes.
///
/// Each service runs on its own runtime, whose threads add `service=<name>` to
/// every log line, including those of the tasks the service spawns.
pub async fn run_config(config: Config) -> Result<()> {
    config.validate()?;
    if config.clickhouse.migrate {
        xatu_clickhouse::migration::up(&config.clickhouse.dsn).await?;
    }
    let services = config
        .services
        .iter()
        .map(|service| {
            let clickhouse = config.clickhouse.clone();
            let service = service.clone();
            let name = service.name.clone();
            let new: NewService = Box::new(move |shutdown| {
                new_service(&clickhouse, &service, shutdown)
                    .with_context(|| format!("creating service {:?}", service.name))
            });
            (name, new)
        })
        .collect();
    supervise(services, &config.metrics_addr, STOP_DEADLINE).await
}

struct Running {
    name: String,
    shutdown: CancellationToken,
    ready: oneshot::Receiver<Result<()>>,
    start: oneshot::Sender<bool>,
    done: oneshot::Receiver<Result<()>>,
    thread: std::thread::JoinHandle<()>,
}

type Stopping = JoinSet<(String, Result<()>)>;

async fn supervise(
    services: Vec<(String, NewService)>,
    metrics_addr: &str,
    stop_deadline: Duration,
) -> Result<()> {
    let mut running = Vec::new();
    let mut failed = None;
    for (name, new) in services {
        match spawn_service(name, new) {
            Ok(service) => running.push(service),
            Err(e) => {
                failed = Some(e);
                break;
            }
        }
    }
    for service in &mut running {
        let ready = match (&mut service.ready).await {
            Ok(ready) => ready,
            Err(_) => Err(anyhow!("service {:?} stopped before it was ready", service.name)),
        };
        if let Err(e) = ready {
            failed.get_or_insert(e);
        }
    }
    let starting = failed.is_none();
    let mut shutdowns = Vec::new();
    let mut stopping = Stopping::new();
    for Running {
        name,
        shutdown,
        start,
        done,
        thread,
        ..
    } in running
    {
        let _ = start.send(starting);
        shutdowns.push(shutdown);
        stopping.spawn(async move {
            let finished = done.await;
            let joined = tokio::task::spawn_blocking(move || thread.join()).await;
            let result = match (finished, joined) {
                (Ok(result), _) => result,
                (Err(_), Ok(Err(panic))) => Err(panicked(&name, panic.as_ref())),
                (Err(_), _) if !starting => Ok(()),
                (Err(_), _) => Err(anyhow!("service {name:?} stopped without a result")),
            };
            (name, result)
        });
    }
    if let Some(e) = failed {
        drain(stopping, stop_deadline).await;
        return Err(e);
    }
    serve_metrics(metrics_addr.to_string());
    while let Some(joined) = stopping.join_next().await {
        let result = joined.map_err(anyhow::Error::from).and_then(|(_, result)| result);
        if let Err(e) = result {
            for shutdown in &shutdowns {
                shutdown.cancel();
            }
            drain(stopping, stop_deadline).await;
            return Err(e);
        }
    }
    Ok(())
}

async fn drain(mut stopping: Stopping, deadline: Duration) {
    let drained = tokio::time::timeout(deadline, async {
        while let Some(joined) = stopping.join_next().await {
            if let Ok((name, Err(e))) = joined {
                tracing::error!(
                    service = name,
                    error = format!("{e:#}"),
                    "Service failed while stopping"
                );
            }
        }
    })
    .await;
    if drained.is_err() {
        tracing::error!(
            services = stopping.len(),
            "Services did not stop before the deadline"
        );
    }
}

fn spawn_service(name: String, new: NewService) -> Result<Running> {
    let runtime = {
        let name = name.clone();
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name(format!("xatu-{name}"))
            .on_thread_start(move || xatu_common::logging::set_thread_field("service", &name))
            .build()?
    };
    let shutdown = CancellationToken::new();
    let (ready_tx, ready) = oneshot::channel();
    let (start, start_rx) = oneshot::channel::<bool>();
    let (done_tx, done) = oneshot::channel();
    let thread = {
        let name = name.clone();
        let shutdown = shutdown.clone();
        std::thread::Builder::new()
            .name(format!("xatu-{name}"))
            .spawn(move || {
                xatu_common::logging::set_thread_field("service", &name);
                let result = runtime.block_on(async {
                    let future = match std::panic::catch_unwind(AssertUnwindSafe(|| new(shutdown))) {
                        Ok(Ok(future)) => future,
                        Ok(Err(e)) => {
                            let _ = ready_tx.send(Err(e));
                            return None;
                        }
                        Err(panic) => {
                            let _ = ready_tx.send(Err(panicked(&name, panic.as_ref())));
                            return None;
                        }
                    };
                    let _ = ready_tx.send(Ok(()));
                    if start_rx.await != Ok(true) {
                        return None;
                    }
                    Some(
                        AssertUnwindSafe(future)
                            .catch_unwind()
                            .await
                            .unwrap_or_else(|panic| Err(panicked(&name, panic.as_ref()))),
                    )
                });
                runtime.shutdown_timeout(RUNTIME_SHUTDOWN_TIMEOUT);
                if let Some(result) = result {
                    let _ = done_tx.send(result);
                }
            })?
    };
    Ok(Running {
        name,
        shutdown,
        ready,
        start,
        done,
        thread,
    })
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
    tokio::spawn(async move {
        let served = async {
            let listener = tokio::net::TcpListener::bind(xatu_common::metrics::normalize_addr(&addr)).await?;
            axum::serve(listener, xatu_common::metrics::router()).await?;
            Ok::<_, anyhow::Error>(())
        };
        if let Err(e) = served.await {
            tracing::error!(error = %e, "Metrics server stopped");
        }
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
    config.insert("metricsSubsystem".into(), metrics_subsystem.into());
    config.insert("defaults".into(), serde_yaml::Value::Mapping(defaults));
    let mut output = serde_yaml::Mapping::new();
    output.insert("name".into(), "clickhouse".into());
    output.insert("type".into(), "clickhouse".into());
    output.insert("shippingMethod".into(), shipping.into());
    output.insert("config".into(), serde_yaml::Value::Mapping(config));
    serde_yaml::Value::Mapping(output)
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
) -> Result<Service> {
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
            Ok(Box::pin(xatu_server::service(name, config, shutdown)?))
        }
        #[cfg(feature = "cannon")]
        "cannon" => {
            outputs(&mut config, &["outputs"], "", "sync");
            Ok(Box::pin(xatu_cannon::service(
                name,
                &clickhouse.dsn,
                config,
                shutdown,
            )?))
        }
        #[cfg(feature = "sentry")]
        "sentry" => {
            outputs(&mut config, &["outputs"], "sentry", "async");
            Ok(Box::pin(xatu_sentry::service(name, config, shutdown)?))
        }
        #[cfg(feature = "mimicry")]
        "mimicry" => {
            outputs(&mut config, &["outputs"], "mimicry", "async");
            Ok(Box::pin(xatu_mimicry::service(name, config, shutdown)?))
        }
        #[cfg(feature = "relay-monitor")]
        "relay-monitor" => {
            outputs(&mut config, &["outputs"], "relay_monitor", "async");
            Ok(Box::pin(xatu_relay_monitor::service(name, config, shutdown)?))
        }
        #[cfg(feature = "discovery")]
        "discovery" => {
            outputs(&mut config, &["outputs"], "discovery", "async");
            Ok(Box::pin(xatu_discovery::service(
                &clickhouse.dsn,
                config,
                shutdown,
            )?))
        }
        other => {
            let _ = (&mut config, name, outputs, shutdown);
            bail!("service type {other:?} is not built into this binary")
        }
    }
}

/// Effective config after defaults, plus keys the YAML set that the config
/// ignores. Service `config` blocks are checked by each component's own
/// `parity_config`.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config: Config = xatu_common::config::load(path)?;
    Ok((serde_json::to_value(&config)?, ignored))
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use xatu_common::processor::{BatchItemProcessor, ItemExporter, Options};

    use super::*;

    fn config(yaml: &str) -> Config {
        xatu_common::config::from_value(serde_yaml::from_str(yaml).unwrap()).unwrap()
    }

    struct Recorder(Arc<std::sync::Mutex<Vec<String>>>);

    #[async_trait::async_trait]
    impl ItemExporter<String> for Recorder {
        async fn export_items(&self, items: &[Arc<String>]) -> Result<()> {
            self.0
                .lock()
                .unwrap()
                .extend(items.iter().map(|i| i.as_ref().clone()));
            Ok(())
        }
    }

    fn service(new: impl FnOnce(CancellationToken) -> Service + Send + 'static) -> NewService {
        Box::new(move |shutdown| Ok(new(shutdown)))
    }

    async fn supervise_briefly(services: Vec<(String, NewService)>) -> Result<()> {
        tokio::time::timeout(
            Duration::from_secs(30),
            supervise(services, "", Duration::from_secs(20)),
        )
        .await
        .expect("the supervisor returns")
    }

    #[tokio::test]
    async fn a_failing_service_stops_its_siblings_which_flush_before_the_error_is_returned() {
        let exported = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (queued_tx, queued_rx) = oneshot::channel();
        let recorder = Recorder(exported.clone());
        let writer = service(move |shutdown| {
            Box::pin(async move {
                let processor = BatchItemProcessor::new(
                    Arc::new(recorder),
                    "writer",
                    Options {
                        batch_timeout: Duration::from_secs(3600),
                        ..Options::default()
                    },
                )?;
                processor.start().await;
                processor.write(vec![Arc::new("queued".to_string())]).await?;
                let _ = queued_tx.send(());
                shutdown.cancelled().await;
                processor.shutdown().await
            })
        });
        let failing = service(move |_| {
            Box::pin(async move {
                let _ = queued_rx.await;
                bail!("lost the beacon node")
            })
        });

        let result = supervise_briefly(vec![("writer".into(), writer), ("failing".into(), failing)]).await;

        assert_eq!(result.unwrap_err().to_string(), "lost the beacon node");
        assert_eq!(*exported.lock().unwrap(), ["queued"]);
    }

    #[tokio::test]
    async fn a_panicking_service_is_a_failure_that_stops_its_siblings() {
        let stopped = Arc::new(AtomicBool::new(false));
        let sibling_stopped = stopped.clone();
        let sibling = service(move |shutdown| {
            Box::pin(async move {
                shutdown.cancelled().await;
                sibling_stopped.store(true, Ordering::SeqCst);
                Ok(())
            })
        });
        let panicking = service(|_| {
            Box::pin(async {
                tokio::task::yield_now().await;
                panic!("index out of bounds")
            })
        });

        let result =
            supervise_briefly(vec![("sibling".into(), sibling), ("panicking".into(), panicking)]).await;

        assert_eq!(
            result.unwrap_err().to_string(),
            "service \"panicking\" panicked: index out of bounds"
        );
        assert!(stopped.load(Ordering::SeqCst));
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
            config("clickhouse: {dsn: 'clickhouse://h:9000/db', insertSettings: {insert_quorum: 0}}")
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
}
