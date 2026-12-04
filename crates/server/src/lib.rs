pub mod auth;
pub mod config;
pub mod coordinator;
pub mod enr;
pub mod events;
pub mod geoip;
pub mod grpc;
pub mod health;
pub mod http_ingester;
pub mod ingest;
pub mod persistence;
pub mod redact;
pub mod serve;
pub mod store;

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, atomic::AtomicI64, atomic::Ordering},
    time::Duration,
};

use anyhow::{Context, Result, anyhow};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;
use tonic::{codec::CompressionEncoding, server::NamedService};
use tonic_health::pb::health_check_response::ServingStatus;
use xatu_proto::xatu::{coordinator_server::CoordinatorServer, event_ingester_server::EventIngesterServer};

pub use config::Config;

const MAX_RECV_MSG_SIZE: usize = 100 * 1024 * 1024;
const EVENT_INGESTER: &str = "xatu.EventIngester";
const COORDINATOR: &str = "xatu.Coordinator";

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    #[arg(
        long,
        default_value = "server.yaml",
        help = "config file (default is server.yaml)"
    )]
    pub config: PathBuf,
    #[arg(
        long = "server-event-ingester-basic-auth-username",
        help = "sets the basic auth username for the event ingester (env: SERVER_EVENT_INGESTER_BASIC_AUTH_USERNAME)"
    )]
    pub basic_auth_username: Option<String>,
    #[arg(
        long = "server-event-ingester-basic-auth-password",
        help = "sets the basic auth password for the event ingester (env: SERVER_EVENT_INGESTER_BASIC_AUTH_PASSWORD)"
    )]
    pub basic_auth_password: Option<String>,
    #[arg(
        long = "server-coordinator-auth-secret",
        help = "sets the auth secret for the coordinator (env: SERVER_COORDINATOR_AUTH_SECRET)"
    )]
    pub coordinator_auth_secret: Option<String>,
    #[arg(long = "metrics-addr", help = "sets the metrics address (env: METRICS_ADDR)")]
    pub metrics_addr: Option<String>,
}

fn override_value(flag: Option<&String>, env: &str) -> Option<String> {
    let mut v = flag.cloned().unwrap_or_default();
    if let Ok(e) = std::env::var(env)
        && !e.is_empty()
    {
        v = e;
    }
    (!v.is_empty()).then_some(v)
}

impl Args {
    fn overrides(&self) -> config::Override {
        config::Override {
            basic_auth_username: override_value(
                self.basic_auth_username.as_ref(),
                "SERVER_EVENT_INGESTER_BASIC_AUTH_USERNAME",
            )
            .unwrap_or_default(),
            basic_auth_password: override_value(
                self.basic_auth_password.as_ref(),
                "SERVER_EVENT_INGESTER_BASIC_AUTH_PASSWORD",
            )
            .unwrap_or_default(),
            coordinator_auth_secret: override_value(
                self.coordinator_auth_secret.as_ref(),
                "SERVER_COORDINATOR_AUTH_SECRET",
            ),
            metrics_addr: override_value(self.metrics_addr.as_ref(), "METRICS_ADDR"),
        }
    }
}

/// Effective config and ignored keys for `bench/parity/config.py`, with the
/// store, geoip and output `config` blocks resolved to their typed configs.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config: Config = xatu_common::config::load(path)?;
    let mut effective = serde_json::to_value(&config)?;
    if config.store.config.is_some() {
        effective["store"]["config"] = match config.store.store_type.as_str() {
            "memory" => serde_json::json!({}),
            "redis-server" | "redis-cluster" => xatu_common::parity::to_json(
                &xatu_common::output::decode::<store::RedisConfig>(&config.store.config)?,
            )?,
            _ => serde_json::to_value(&config.store.config)?,
        };
    }
    if config.geoip.config.is_some() && config.geoip.provider_type == "maxmind" {
        effective["geoip"]["config"] = xatu_common::parity::to_json(&xatu_common::output::decode::<
            geoip::MaxmindConfig,
        >(&config.geoip.config)?)?;
    }
    effective["services"]["eventIngester"]["outputs"] =
        xatu_common::parity::outputs(&config.services.event_ingester.outputs)?;
    Ok((effective, ignored))
}

fn spawn_clock_drift(server: String, drift: ingest::ClockDrift) {
    tokio::spawn(async move {
        let client = rsntp::AsyncSntpClient::new();
        let mut tick = tokio::time::interval(Duration::from_secs(300));
        loop {
            tick.tick().await;
            match client.synchronize(server.as_str()).await {
                Ok(r) => {
                    let nanos = (r.clock_offset().as_secs_f64() * 1e9) as i64;
                    drift.store(nanos, Ordering::Relaxed);
                    tracing::info!(component = "server", drift = nanos, "Updated clock drift");
                }
                Err(e) => tracing::error!(component = "server", error = %e, "Failed to sync clock drift"),
            }
        }
    });
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        if let Ok(mut term) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            tokio::select! {
                _ = ctrl_c => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = ctrl_c.await;
}

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let mut cfg: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &cfg.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    cfg.validate()?;
    cfg.apply_overrides(&args.overrides())
        .map_err(|e| anyhow!("failed to apply overrides: {e}"))?;
    let shutdown = CancellationToken::new();
    let (ready, started) = oneshot::channel();
    tokio::spawn({
        let shutdown = shutdown.clone();
        async move {
            if started.await.is_ok() {
                shutdown_signal().await;
                shutdown.cancel();
            }
        }
    });
    start(cfg, shutdown, ready).await?;
    tracing::info!("Xatu server exited - cya!");
    Ok(())
}

/// Builds the server of a `xatu run` service from its `config` block, with
/// the event ingester enabled and the service `name` as its client name salt
/// unless the block sets them. The returned future sends `ready` once it is
/// listening, and runs it until `shutdown` is cancelled; `xatu run` serves its
/// metrics and handles signals.
pub fn service(
    name: &str,
    mut config: serde_yaml::Value,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<impl Future<Output = Result<()>> + use<>> {
    xatu_common::config::set_default(
        &mut config,
        &["services", "eventIngester", "enabled"],
        true.into(),
    );
    xatu_common::config::set_default(
        &mut config,
        &["services", "eventIngester", "clientNameSalt"],
        name.into(),
    );
    let mut cfg: Config = xatu_common::config::from_value(config)?;
    cfg.metrics_addr.clear();
    cfg.validate()?;
    Ok(start(cfg, shutdown, ready))
}

async fn start(cfg: Config, shutdown: CancellationToken, ready: oneshot::Sender<()>) -> Result<()> {
    let _otel =
        xatu_common::observability::setup(&cfg.tracing, "xatu-server", &xatu_common::version::short())?;

    let drift: ingest::ClockDrift = Arc::new(AtomicI64::new(0));
    let persistence = if cfg.persistence.enabled {
        Some(Arc::new(persistence::Client::new(&cfg.persistence)?))
    } else {
        None
    };
    let cache = Arc::new(store::Cache::new(&cfg.store)?);
    cache.spawn_janitor();
    let geo = if cfg.geoip.enabled {
        Some(Arc::new(geoip::Provider::new(&cfg.geoip)?))
    } else {
        None
    };

    let ingester = if cfg.services.event_ingester.enabled {
        Some(Arc::new(
            ingest::Pipeline::new(
                "event-ingester",
                &cfg.services.event_ingester,
                drift.clone(),
                geo.clone(),
                cache.clone(),
            )
            .map_err(|e| anyhow!("failed to create pipeline: {e}"))?,
        ))
    } else {
        None
    };
    let coordinator = if cfg.services.coordinator.enabled {
        let Some(p) = persistence.clone() else {
            return Err(anyhow!("coordinator: persistence is required"));
        };
        Some(Arc::new(coordinator::CoordinatorService::new(
            cfg.services.coordinator.clone(),
            p,
            geo.clone(),
        )?))
    } else {
        None
    };
    let http = if cfg.http_ingester.enabled {
        Some(Arc::new(
            ingest::Pipeline::new(
                "http-ingester",
                &cfg.services.event_ingester,
                drift.clone(),
                geo.clone(),
                cache.clone(),
            )
            .map_err(|e| anyhow!("failed to create HTTP ingester: failed to create pipeline: {e}"))?,
        ))
    } else {
        None
    };

    spawn_clock_drift(cfg.ntp_server.clone(), drift.clone());
    if !cfg.metrics_addr.is_empty() {
        tracing::info!(component = "server", addr = %cfg.metrics_addr, "Starting metrics server");
        xatu_common::metrics::spawn(&cfg.metrics_addr);
    }
    if let Some(addr) = &cfg.pprof_addr {
        tracing::info!(component = "server", addr = %addr, "Starting pprof server");
        xatu_common::pprof::serve(addr).await?;
    }

    let health = health::Health::default();

    let limits = match &cfg.keepalive_params {
        Some(k) if k.enabled == Some(true) => {
            tracing::info!(component = "server", params = %k.describe(), "Enabling keepalive");
            serve::Limits {
                keepalive_interval: k.time,
                keepalive_timeout: k.timeout,
                max_connection_idle: k.max_connection_idle,
                max_connection_age: k.max_connection_age,
                max_connection_age_grace: k.max_connection_age_grace,
            }
        }
        _ => {
            tracing::info!(component = "server", "Keepalive disabled");
            serve::Limits::default()
        }
    };
    let mut routes = tonic::service::RoutesBuilder::default();
    routes.add_service(health.service());
    let mut registered = vec![(health::HealthService::NAME.to_string(), health::Health::methods())];

    if let Some(p) = &ingester {
        tracing::info!("server/module" = "event-ingester", "Starting module");
        p.start()
            .await
            .map_err(|e| anyhow!("failed to start pipeline: {e}"))?;
        routes.add_service(
            EventIngesterServer::new(grpc::EventIngesterService { pipeline: p.clone() })
                .accept_compressed(CompressionEncoding::Gzip)
                .send_compressed(CompressionEncoding::Gzip)
                .max_decoding_message_size(MAX_RECV_MSG_SIZE),
        );
        registered.push((
            EVENT_INGESTER.to_string(),
            grpc::descriptor_methods(EVENT_INGESTER)?,
        ));
        health.set("event-ingester", ServingStatus::Serving);
    }
    if let Some(c) = &coordinator {
        tracing::info!("server/module" = "coordinator", "Starting module");
        routes.add_service(
            CoordinatorServer::from_arc(c.clone())
                .accept_compressed(CompressionEncoding::Gzip)
                .send_compressed(CompressionEncoding::Gzip)
                .max_decoding_message_size(MAX_RECV_MSG_SIZE),
        );
        registered.push((COORDINATOR.to_string(), grpc::descriptor_methods(COORDINATOR)?));
        c.start().await;
        health.set("coordinator", ServingStatus::Serving);
    }
    if cfg.grpc_reflection {
        let builder = || {
            tonic_reflection::server::Builder::configure()
                .register_encoded_file_descriptor_set(xatu_proto::FILE_DESCRIPTOR_SET)
                .register_encoded_file_descriptor_set(tonic_health::pb::FILE_DESCRIPTOR_SET)
        };
        routes
            .add_service(builder().build_v1()?)
            .add_service(builder().build_v1alpha()?);
        for service in [
            "grpc.reflection.v1.ServerReflection",
            "grpc.reflection.v1alpha.ServerReflection",
        ] {
            registered.push((
                service.to_string(),
                vec![("ServerReflectionInfo".to_string(), grpc::method_type(true, true))],
            ));
        }
    }
    for (service, methods) in &registered {
        grpc::register(service, methods);
    }
    let mut routes = routes.routes();
    let axum_router = std::mem::take(routes.axum_router_mut());
    let known = Arc::new(registered.into_iter().collect::<grpc::KnownMethods>());
    *routes.axum_router_mut() = axum_router
        .fallback(grpc::unknown_service)
        .layer(axum::middleware::from_fn_with_state(known, grpc::unknown_method))
        .layer(axum::middleware::from_fn(xatu_common::observability::grpc_server));
    let routes = routes.prepare();

    let (stop_tx, stop_rx) = watch::channel(false);
    let mut http_task = None;
    if let Some(p) = &http {
        let addr = xatu_common::metrics::normalize_addr(&cfg.http_ingester.addr);
        tracing::info!("server/module" = "http-ingester", addr = %cfg.http_ingester.addr, "Starting HTTP ingester");
        p.start()
            .await
            .map_err(|e| anyhow!("failed to start pipeline: {e}"))?;
        let listener = tokio::net::TcpListener::bind(&addr).await?;
        let app = http_ingester::router(p.clone())
            .layer(axum::middleware::from_fn(xatu_common::observability::http_server));
        let mut rx = stop_rx.clone();
        http_task = Some(tokio::spawn(async move {
            axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(async move {
                    let _ = rx.wait_for(|v| *v).await;
                })
                .await
        }));
    }

    let addr: SocketAddr = xatu_common::metrics::parse_addr(&cfg.addr).context("invalid addr")?;
    tracing::info!(component = "server", addr = %cfg.addr, "Starting gRPC server with health checks enabled");
    let incoming = tonic::transport::server::TcpIncoming::bind(addr)
        .map_err(|e| anyhow!("failed to listen: {e}"))?
        .with_nodelay(Some(true));
    let mut grpc_rx = stop_rx.clone();
    let mut grpc_task = tokio::spawn(serve::serve(routes, incoming, limits, async move {
        let _ = grpc_rx.wait_for(|v| *v).await;
    }));

    let _ = ready.send(());
    tokio::select! {
        () = shutdown.cancelled() => {}
        res = &mut grpc_task => {
            res?;
            return Err(anyhow!("gRPC server exited unexpectedly"));
        }
    }
    tracing::info!(
        component = "server",
        pre_stop_sleep_seconds = cfg.pre_stop_sleep_seconds,
        "Stopping server"
    );
    tokio::time::sleep(Duration::from_secs(cfg.pre_stop_sleep_seconds)).await;
    health.set("", ServingStatus::NotServing);
    let _ = stop_tx.send(true);
    grpc_task.await?;
    if let Some(p) = &ingester {
        tracing::info!("server/module" = "event-ingester", "Stopping module");
        health.set("event-ingester", ServingStatus::NotServing);
        p.stop()
            .await
            .map_err(|e| anyhow!("rpc error: code = Internal desc = {e}"))?;
    }
    if let Some(c) = &coordinator {
        c.stop().await;
        tracing::info!("server/module" = "coordinator", "Module stopped");
        health.set("coordinator", ServingStatus::NotServing);
    }
    if let Some(t) = http_task {
        tracing::info!("server/module" = "http-ingester", "Stopping HTTP ingester");
        if let Some(p) = &http {
            p.stop()
                .await
                .map_err(|e| anyhow!("failed to stop pipeline: {e}"))?;
        }
        t.await??;
    }
    tracing::info!(component = "server", "Server stopped");
    Ok(())
}
