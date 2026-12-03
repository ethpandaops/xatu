//! `xatu run`: several services in one process from one config file, all
//! writing to one `ClickHouse` database (Go's `pkg/run`).

use std::{path::PathBuf, pin::Pin};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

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

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let config: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &config.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    run_config(config).await?;
    tracing::info!("Xatu exited - cya!");
    Ok(())
}

/// Applies the `ClickHouse` schema when configured, then starts every service.
/// Returns the first error a service returns, or `Ok` once every service has
/// stopped.
///
/// Each service runs on its own runtime, whose threads add `service=<name>` to
/// every log line, including those of the tasks the service spawns.
pub async fn run_config(config: Config) -> Result<()> {
    config.validate()?;
    if config.clickhouse.migrate {
        xatu_clickhouse::migration::up(&config.clickhouse.dsn).await?;
    }
    let (ready_tx, mut ready_rx) = tokio::sync::mpsc::unbounded_channel();
    let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut starts = Vec::new();
    for service in &config.services {
        let (start_tx, start_rx) = tokio::sync::oneshot::channel::<bool>();
        starts.push(start_tx);
        spawn_service(
            config.clickhouse.clone(),
            service.clone(),
            ready_tx.clone(),
            start_rx,
            done_tx.clone(),
        )?;
    }
    drop((ready_tx, done_tx));
    let mut failed = None;
    for _ in &config.services {
        match ready_rx.recv().await {
            Some(Ok(())) => {}
            Some(Err(e)) => {
                failed.get_or_insert(e);
            }
            None => {
                failed.get_or_insert(anyhow::anyhow!("service runtime exited before starting"));
            }
        }
    }
    let ok = failed.is_none();
    for start in starts {
        let _ = start.send(ok);
    }
    if let Some(e) = failed {
        return Err(e);
    }
    serve_metrics(config.metrics_addr.clone());
    while let Some(result) = done_rx.recv().await {
        result?;
    }
    Ok(())
}

fn spawn_service(
    clickhouse: ClickHouseConfig,
    service: ServiceConfig,
    ready: tokio::sync::mpsc::UnboundedSender<Result<()>>,
    start: tokio::sync::oneshot::Receiver<bool>,
    done: tokio::sync::mpsc::UnboundedSender<Result<()>>,
) -> Result<()> {
    let name = service.name.clone();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name(format!("xatu-{name}"))
        .on_thread_start(move || xatu_common::logging::set_thread_field("service", &name))
        .build()?;
    std::thread::Builder::new()
        .name(format!("xatu-{}", service.name))
        .spawn(move || {
            xatu_common::logging::set_thread_field("service", &service.name);
            runtime.block_on(async move {
                let future = match new_service(&clickhouse, &service)
                    .with_context(|| format!("creating service {:?}", service.name))
                {
                    Ok(future) => {
                        let _ = ready.send(Ok(()));
                        future
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                        return;
                    }
                };
                if start.await != Ok(true) {
                    return;
                }
                let _ = done.send(future.await);
            });
        })?;
    Ok(())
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

/// Puts `output` first in the outputs list at `path` of a service's config
/// block, creating the list when the block has none.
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

fn new_service(clickhouse: &ClickHouseConfig, service: &ServiceConfig) -> Result<Service> {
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
            Ok(Box::pin(xatu_server::service(name, config)?))
        }
        #[cfg(feature = "cannon")]
        "cannon" => {
            outputs(&mut config, &["outputs"], "", "sync");
            Ok(Box::pin(xatu_cannon::service(name, &clickhouse.dsn, config)?))
        }
        #[cfg(feature = "sentry")]
        "sentry" => {
            outputs(&mut config, &["outputs"], "sentry", "async");
            Ok(Box::pin(xatu_sentry::service(name, config)?))
        }
        #[cfg(feature = "mimicry")]
        "mimicry" => {
            outputs(&mut config, &["outputs"], "mimicry", "async");
            Ok(Box::pin(xatu_mimicry::service(name, config)?))
        }
        #[cfg(feature = "relay-monitor")]
        "relay-monitor" => {
            outputs(&mut config, &["outputs"], "relay_monitor", "async");
            Ok(Box::pin(xatu_relay_monitor::service(name, config)?))
        }
        #[cfg(feature = "discovery")]
        "discovery" => {
            outputs(&mut config, &["outputs"], "discovery", "async");
            Ok(Box::pin(xatu_discovery::service(&clickhouse.dsn, config)?))
        }
        other => {
            let _ = (&mut config, name, outputs);
            bail!("service type {other:?} is not built into this binary")
        }
    }
}

/// Effective config after defaults, plus keys the YAML set that Rust ignores,
/// for the Go-versus-Rust config parity check. Service `config` blocks are
/// compared by each component's own check.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config: Config = xatu_common::config::load(path)?;
    Ok((serde_json::to_value(&config)?, ignored))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(yaml: &str) -> Config {
        xatu_common::config::from_value(serde_yaml::from_str(yaml).unwrap()).unwrap()
    }

    #[test]
    fn validation_errors_follow_go() {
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
