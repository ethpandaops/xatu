mod beacon;
mod config;
mod consensus;
mod coordinator;
mod devnet;
mod disc;
mod events;
mod execution;
mod metrics;
mod records;
mod rpc;
mod status;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use futures::FutureExt;
use tokio::{
    sync::{SetOnce, mpsc, oneshot},
    time::sleep,
};
use tokio_util::sync::CancellationToken;
use xatu_common::{
    output::{self, Sink},
    processor::ShippingMethod,
};
use xatu_proto::xatu::{ConsensusNodeStatus, DecoratedEvent, ExecutionNodeStatus};

use crate::{
    config::{Config, P2pKind, XatuConfig},
    coordinator::{Client, Seen, SeenRecords},
    disc::{DiscV4, DiscV5, Found},
    events::EventBuilder,
    metrics::METRICS,
    status::{STALE_INTERVAL, Status},
};

#[derive(Debug, Clone, clap::Args)]
pub struct Args {
    #[arg(
        long,
        default_value = "discovery.yaml",
        help = "config file (default is discovery.yaml)"
    )]
    pub config: PathBuf,
    #[arg(
        long = "metrics-addr",
        help = "metrics address (env: METRICS_ADDR). If set, overrides the metrics address in the config file."
    )]
    pub metrics_addr: Option<String>,
}

const DUPLICATE_TTL: Duration = Duration::from_hours(2);
const CACHE_METRICS_INTERVAL: Duration = Duration::from_secs(5);
const SINK_ERROR_LOG_WINDOW: Duration = Duration::from_secs(10);
const WORKERS_STOP_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const MODULE_CACHE: &str = "ethcore/cache";
pub(crate) const MODULE_DISC: &str = "ethcore/discovery/discV5";
pub(crate) const MODULE_P2P: &str = "discovery/p2p";

pub async fn run(args: Args, log: xatu_common::logging::Flags) -> Result<()> {
    let mut config: Config = xatu_common::config::load(&args.config)?;
    xatu_common::logging::init(&log, &config.logging_level, "");
    tracing::info!(location = %args.config.display(), "Loaded config");
    config.validate()?;

    let metrics_override = std::env::var("METRICS_ADDR")
        .ok()
        .filter(|v| !v.is_empty())
        .or(args.metrics_addr.filter(|v| !v.is_empty()));
    if let Some(addr) = metrics_override {
        tracing::info!(address = %addr, "Overriding metrics address");
        config.metrics_addr = addr;
    }
    start(config, CancellationToken::new(), oneshot::channel().0).await?;
    tracing::info!("Xatu discovery exited - cya!");
    Ok(())
}

/// Builds the discovery of a `xatu run` service from its `config` block,
/// keeping node records in `ClickHouse` at `dsn` unless the block sets another
/// coordinator. The returned future sends `ready` once it is up, and runs it
/// until a shutdown signal or until `shutdown` is cancelled; `xatu run` serves
/// its metrics.
pub fn service(
    dsn: &str,
    mut config: serde_yaml::Value,
    shutdown: CancellationToken,
    ready: oneshot::Sender<()>,
) -> Result<impl Future<Output = Result<()>> + use<>> {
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
    let _otel =
        xatu_common::observability::setup(&config.tracing, "xatu-discovery", &xatu_common::version::short())?;
    if let Some(addr) = &config.pprof_addr {
        tracing::info!("Serving pprof at {addr}");
        if let Err(e) = xatu_common::pprof::serve(addr).await {
            tracing::error!(error = %e, "PProf server error");
        }
    }

    let sinks = config
        .outputs
        .iter()
        .map(|o| {
            output::new_sink(o, ShippingMethod::Async)
                .with_context(|| format!("failed to create sink {}", o.name))
        })
        .collect::<Result<Vec<_>>>()?;
    let seen = SeenRecords::default();
    let coordinator = Arc::new(Client::new(&config.coordinator, seen.clone()).await?);
    tracing::info!(module = MODULE_CACHE, "Duplicate cache started");
    let id = uuid::Uuid::new_v4().to_string();
    let cancel = CancellationToken::new();

    serve_metrics(&config.metrics_addr);
    tracing::info!(version = %xatu_common::version::full(), id = %id, "Starting Xatu in discovery mode");
    coordinator.start().await;

    let mut kind = config.p2p.kind()?;
    if let P2pKind::Xatu(x) = &mut kind {
        apply_network_config(x).await?;
    }
    let (found_tx, found_rx) = mpsc::channel::<Found>(4096);
    let records = tokio::spawn(handle_node_records(
        found_rx,
        coordinator.clone(),
        seen,
        cancel.clone(),
    ));
    let v4 = Arc::new(DiscV4::new());
    let v5 = Arc::new(DiscV5::new());
    start_p2p(&kind, &v4, &v5, &found_tx, &cancel)?;

    let eth = config.p2p.ethereum.clone().unwrap_or_default();
    let builder = Arc::new(EventBuilder {
        id,
        network_override: eth.network_override.clone(),
    });
    let crawler = Arc::new(SetOnce::new());
    tokio::spawn(start_crawler(
        eth.clone(),
        kind.consensus().clone(),
        crawler.clone(),
        cancel.clone(),
    ));

    let suppressors: Arc<Vec<Suppressor>> = Arc::new(sinks.iter().map(|_| Suppressor::default()).collect());
    let status = Arc::new(Status::new(
        kind.execution().clone(),
        kind.consensus().clone(),
        crawler,
        execution_handler(
            &kind,
            coordinator.clone(),
            sinks.clone(),
            suppressors.clone(),
            builder.clone(),
        ),
        consensus_handler(coordinator.clone(), sinks.clone(), suppressors, builder),
        cancel.clone(),
    ));
    start_crons(&status, &coordinator, &cancel);

    for sink in &sinks {
        tracing::info!(r#type = sink.sink_type(), name = sink.name(), "Starting sink");
        sink.start().await?;
    }

    let _ = ready.send(());
    tokio::select! {
        () = wait_for_signal() => {}
        () = shutdown.cancelled() => {}
    }
    cancel.cancel();
    v4.stop().await;
    v5.stop().await;
    tracing::info!(module = MODULE_CACHE, "Stopping duplicate cache");
    let _ = records.await;
    tracing::info!(module = MODULE_CACHE, "Duplicate cache stopped");
    if status.wait_idle(WORKERS_STOP_TIMEOUT).await {
        tracing::info!(module = MODULE_P2P, "All active workers finished");
    } else {
        tracing::warn!(
            module = MODULE_P2P,
            "Timeout waiting for active workers to finish"
        );
    }
    tracing::info!("Flushing sinks");
    for sink in &sinks {
        sink.stop().await?;
    }
    coordinator.stop().await?;
    Ok(())
}

/// Builds the effective config the way `run` does, plus every config key the
/// config ignores.
pub fn parity_config(path: &std::path::Path) -> Result<(serde_json::Value, Vec<String>)> {
    let mut ignored = xatu_common::parity::ignored_keys::<Config>(path)?;
    let config: Config = xatu_common::config::load(path)?;
    let mut effective = serde_json::to_value(&config)?;
    effective["outputs"] = xatu_common::parity::outputs(&config.outputs)?;
    let (p2p, p2p_ignored) = config.p2p.parity()?;
    if let Some(p2p) = p2p {
        effective["p2p"]["config"] = p2p;
    }
    ignored.extend(p2p_ignored);
    Ok((effective, ignored))
}

fn serve_metrics(addr: &str) {
    if addr.is_empty() {
        return;
    }
    tracing::info!("Serving metrics at {addr}");
    let addr = xatu_common::metrics::normalize_addr(addr);
    tokio::spawn(async move {
        let served = async {
            let listener = tokio::net::TcpListener::bind(&addr).await?;
            axum::serve(listener, xatu_common::metrics::router()).await?;
            Ok::<_, anyhow::Error>(())
        };
        if let Err(e) = served.await {
            tracing::error!(error = %e, "Metrics server error");
        }
    });
}

async fn apply_network_config(x: &mut XatuConfig) -> Result<()> {
    let Some(url) = x
        .network_config
        .as_ref()
        .map(|n| n.url.clone())
        .filter(|u| !u.is_empty())
    else {
        return Ok(());
    };
    tracing::info!(url = %xatu_common::redact::origin(&url), "Fetching network configuration from URL");
    let fetched = devnet::fetch(&url)
        .await
        .context("failed to fetch network config")?;
    x.network_ids = vec![fetched.chain_id];
    x.fork_id_hashes = vec![fetched.fork_id_hash.clone()];
    x.fork_digests.clone_from(&fetched.fork_digests);
    x.boot_nodes.clone_from(&fetched.boot_nodes);
    x.enodes.clone_from(&fetched.enodes);
    tracing::info!(
        chain_id = fetched.chain_id,
        fork_id_hash = %fetched.fork_id_hash,
        fork_digests = ?fetched.fork_digests,
        boot_nodes = fetched.boot_nodes.len(),
        enodes = fetched.enodes.len(),
        "Applied network configuration from URL"
    );
    Ok(())
}

async fn start_crawler(
    eth: config::EthereumConfig,
    consensus: config::ConsensusConfig,
    slot: Arc<SetOnce<Arc<consensus::Crawler>>>,
    cancel: CancellationToken,
) {
    metrics::init_crawler();
    let mut delay = Duration::from_secs(1);
    loop {
        match consensus::Crawler::new(&eth, &consensus, cancel.clone()).await {
            Ok(c) => {
                let _ = slot.set(c);
                return;
            }
            Err(e) => tracing::warn!(error = %e, retry_in = ?delay, "Failed to start consensus crawler"),
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            () = sleep(delay) => {}
        }
        delay = (delay * 2).min(Duration::from_secs(15));
    }
}

async fn wait_for_signal() {
    let mut term = match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(error = %e, "failed to install SIGTERM handler");
            let _ = tokio::signal::ctrl_c().await;
            return;
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => tracing::info!("Caught signal: interrupt"),
        _ = term.recv() => tracing::info!("Caught signal: terminated"),
    }
}

fn start_p2p(
    kind: &P2pKind,
    v4: &DiscV4,
    v5: &Arc<DiscV5>,
    found: &mpsc::Sender<Found>,
    cancel: &CancellationToken,
) -> Result<()> {
    match kind {
        P2pKind::Static(c) => {
            if c.disc_v4 {
                v4.update_boot_nodes(&c.boot_nodes)?;
                v4.start(c.restart, found.clone(), cancel.clone());
            }
            if c.disc_v5 {
                v5.update_boot_nodes(&c.boot_nodes)?;
                v5.start(c.restart, found.clone(), cancel.clone());
            }
        }
        P2pKind::Xatu(c) => {
            if c.disc_v5 && !c.boot_nodes.is_empty() {
                tracing::info!(
                    count = c.boot_nodes.len(),
                    "Starting seed discovery with boot nodes from network config"
                );
                v5.update_boot_nodes(&c.boot_nodes)
                    .context("failed to update discV5 with seed boot nodes")?;
                v5.start(c.restart, found.clone(), cancel.clone());
            }
            if c.disc_v4 && !c.enodes.is_empty() {
                tracing::info!(
                    count = c.enodes.len(),
                    "Starting seed discovery with enodes from network config"
                );
                v4.update_boot_nodes(&c.enodes)
                    .context("failed to update discV4 with seed enodes")?;
                v4.start(c.restart, found.clone(), cancel.clone());
            }
            if c.disc_v5 {
                start_coordinator_seeds(c, v5.clone(), found.clone(), cancel.clone())?;
            }
        }
    }
    Ok(())
}

fn start_coordinator_seeds(
    c: &XatuConfig,
    disc: Arc<DiscV5>,
    found: mpsc::Sender<Found>,
    cancel: CancellationToken,
) -> Result<()> {
    let rpc = coordinator::Rpc::new(&c.address, c.tls, &c.headers)?;
    let decode = |list: &[String]| -> Vec<Vec<u8>> {
        list.iter()
            .map(|h| hex::decode(h.get(2..).unwrap_or_default()).unwrap_or_default())
            .collect()
    };
    let (network_ids, fork_id_hashes, fork_digests) = (
        c.network_ids.clone(),
        decode(&c.fork_id_hashes),
        decode(&c.fork_digests),
    );
    let restart = c.restart;
    tokio::spawn(async move {
        loop {
            let records = [
                rpc.discovery_execution_record(network_ids.clone(), fork_id_hashes.clone())
                    .await
                    .map_err(|e| (e, "Failed to get a execution discovery node record")),
                rpc.discovery_consensus_record(network_ids.clone(), fork_digests.clone())
                    .await
                    .map_err(|e| (e, "Failed to get a consensus discovery node record")),
            ];
            let mut seeds = Vec::new();
            for record in records {
                match record {
                    Ok(record) => seeds.push(record),
                    Err((e, msg)) => tracing::error!(error = %e, "{msg}"),
                }
            }
            if !seeds.is_empty() {
                match disc.update_coordinator_records(&seeds) {
                    Ok(()) => disc.start(restart, found.clone(), cancel.clone()),
                    Err(e) => tracing::error!(error = %e, "Failed to update discV5 boot nodes"),
                }
            }
            tokio::select! {
                () = cancel.cancelled() => return,
                () = sleep(restart) => {}
            }
        }
    });
    Ok(())
}

async fn handle_node_records(
    mut rx: mpsc::Receiver<Found>,
    coordinator: Arc<Client>,
    seen: SeenRecords,
    cancel: CancellationToken,
) {
    let mut purge = tokio::time::interval(CACHE_METRICS_INTERVAL);
    let store = ["node"];
    loop {
        tokio::select! {
            () = cancel.cancelled() => {
                rx.close();
                while let Some(found) = rx.recv().await {
                    handle_node_record(found, &coordinator, &seen).await;
                }
                return;
            }
            _ = purge.tick() => {
                let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
                let before = seen.len();
                seen.retain(|_, entry| entry.at.elapsed() < DUPLICATE_TTL);
                let evicted = before - seen.len();
                if evicted > 0 {
                    METRICS.cache_evictions.with_label_values(&store).inc_by(evicted as f64);
                }
                METRICS.cache_size.with_label_values(&store).set(seen.len() as f64);
            }
            found = rx.recv() => {
                let Some(found) = found else { return };
                handle_node_record(found, &coordinator, &seen).await;
            }
        }
    }
}

async fn handle_node_record((record, source): Found, coordinator: &Client, seen: &SeenRecords) {
    {
        let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        match seen.get_mut(&record) {
            Some(entry) if entry.at.elapsed() < DUPLICATE_TTL && !entry.resend => {
                tracing::debug!(enr = %record, time_since_first_item = ?entry.at.elapsed(), "Duplicate node received");
                return;
            }
            Some(entry) if entry.at.elapsed() < DUPLICATE_TTL => entry.resend = false,
            _ => {
                seen.insert(
                    record.clone(),
                    Seen {
                        at: Instant::now(),
                        resend: false,
                        counted: false,
                    },
                );
            }
        }
    }
    let res = coordinator.handle_new_node_record(record.clone()).await;
    let first_handoff = {
        let mut seen = seen.lock().unwrap_or_else(PoisonError::into_inner);
        match (res.is_ok(), seen.get_mut(&record)) {
            (true, Some(entry)) => !std::mem::replace(&mut entry.counted, true),
            (false, Some(entry)) => {
                entry.resend = true;
                false
            }
            (ok, None) => ok,
        }
    };
    if let Err(e) = res {
        tracing::error!(error = %e, topic = "node_record", module = MODULE_DISC, "Subscriber error");
    } else if first_handoff {
        METRICS.discovered_node_records.with_label_values(&[source]).inc();
    }
}

#[derive(Default)]
struct Suppressor(Mutex<(Option<Instant>, u64)>);

impl Suppressor {
    fn allow(&self, now: Instant) -> Option<u64> {
        let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if state.0.is_some_and(|next| now < next) {
            state.1 += 1;
            return None;
        }
        state.0 = Some(now + SINK_ERROR_LOG_WINDOW);
        Some(std::mem::take(&mut state.1))
    }
}

async fn send_to_sinks(sinks: &[Arc<dyn Sink>], suppressors: &[Suppressor], event: DecoratedEvent) {
    let event_type = event
        .event
        .as_ref()
        .and_then(|e| xatu_proto::xatu::event::Name::try_from(e.name).ok())
        .map_or_else(String::new, |n| n.as_str_name().to_string());
    let event = Arc::new(event);
    for (sink, suppressor) in sinks.iter().zip(suppressors) {
        if let Err(e) = sink.handle_new_decorated_event(event.clone()).await
            && let Some(suppressed) = suppressor.allow(Instant::now())
        {
            tracing::error!(
                error = %e,
                sink = sink.sink_type(),
                event_type = %event_type,
                suppressed,
                "Failed to send event to sink"
            );
        }
    }
}

fn execution_handler(
    kind: &P2pKind,
    coordinator: Arc<Client>,
    sinks: Vec<Arc<dyn Sink>>,
    suppressors: Arc<Vec<Suppressor>>,
    builder: Arc<EventBuilder>,
) -> status::ExecutionHandler {
    let network_ids = kind.network_ids().to_vec();
    let fork_id_hashes = kind.fork_id_hashes().to_vec();
    let emit_events = kind.is_xatu() || !kind.network_ids().is_empty();
    Arc::new(move |status: ExecutionNodeStatus| {
        let (coordinator, sinks, suppressors, builder) = (
            coordinator.clone(),
            sinks.clone(),
            suppressors.clone(),
            builder.clone(),
        );
        let (network_ids, fork_id_hashes) = (network_ids.clone(), fork_id_hashes.clone());
        async move {
            let fork = status
                .fork_id
                .as_ref()
                .map_or_else(|| "0x".to_string(), |f| format!("0x{}", hex::encode(&f.hash)));
            if !network_ids.is_empty() && !network_ids.contains(&status.network_id) {
                tracing::warn!(
                    network_id = status.network_id,
                    module = MODULE_P2P,
                    "skipping execution status for network id"
                );
                return;
            }
            if !fork_id_hashes.is_empty() && !fork_id_hashes.contains(&fork) {
                tracing::warn!(
                    fork_id_hash = %fork,
                    module = MODULE_P2P,
                    "skipping execution status for fork id hash"
                );
                return;
            }
            METRICS
                .node_record_statuses
                .with_label_values(&[&status.network_id.to_string(), "execution", &fork])
                .inc();
            if emit_events {
                send_to_sinks(&sinks, &suppressors, builder.execution(&status)).await;
            }
            if let Err(e) = coordinator.handle_execution_status(status).await {
                tracing::error!(error = %e, topic = "execution_status", module = MODULE_P2P, "Subscriber error");
            }
        }
        .boxed()
    })
}

fn consensus_handler(
    coordinator: Arc<Client>,
    sinks: Vec<Arc<dyn Sink>>,
    suppressors: Arc<Vec<Suppressor>>,
    builder: Arc<EventBuilder>,
) -> status::ConsensusHandler {
    Arc::new(move |status: ConsensusNodeStatus| {
        let (coordinator, sinks, suppressors, builder) = (
            coordinator.clone(),
            sinks.clone(),
            suppressors.clone(),
            builder.clone(),
        );
        async move {
            METRICS
                .node_record_statuses
                .with_label_values(&[
                    &status.network_id.to_string(),
                    "consensus",
                    &format!("0x{}", hex::encode(&status.fork_digest)),
                ])
                .inc();
            send_to_sinks(&sinks, &suppressors, builder.consensus(&status)).await;
            if let Err(e) = coordinator.handle_consensus_status(status).await {
                tracing::error!(error = %e, topic = "consensus_status", module = MODULE_P2P, "Subscriber error");
            }
        }
        .boxed()
    })
}

fn start_crons(status: &Arc<Status>, coordinator: &Arc<Client>, cancel: &CancellationToken) {
    let (status, coordinator, cancel) = (status.clone(), coordinator.clone(), cancel.clone());
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(STALE_INTERVAL);
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                _ = tick.tick() => {}
            }
            let (s, c) = (status.clone(), coordinator.clone());
            tokio::spawn(async move {
                tracing::info!(
                    records = s.active_execution(),
                    "Execution records currently trying to dial"
                );
                if s.active_execution() == 0 {
                    tracing::info!(
                        "No active execution records to dial, requesting stale records from coordinator"
                    );
                    match c.list_stale_execution().await {
                        Ok(records) => {
                            tracing::info!(
                                records = records.len(),
                                "Adding stale execution node records to status"
                            );
                            s.add_execution_node_records(records);
                        }
                        Err(e) => tracing::error!(error = %e, "Failed to list stale execution node records"),
                    }
                }
            });
            let (s, c) = (status.clone(), coordinator.clone());
            tokio::spawn(async move {
                tracing::info!(
                    records = s.active_consensus(),
                    "Consensus records currently trying to dial"
                );
                if s.active_consensus() == 0 {
                    tracing::info!(
                        "No active consensus records to dial, requesting stale records from coordinator"
                    );
                    match c.list_stale_consensus().await {
                        Ok(records) => {
                            tracing::info!(
                                records = records.len(),
                                "Adding stale consensus node records to status"
                            );
                            s.add_consensus_node_records(records);
                        }
                        Err(e) => tracing::error!(error = %e, "Failed to list stale consensus node records"),
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use discv5::Enr;
    use enr::CombinedKey;
    use tonic::{
        Request, Response, Status,
        codec::CompressionEncoding,
        transport::{Server, server::TcpIncoming},
    };
    use xatu_proto::xatu::{
        self as x,
        coordinator_server::{self, CoordinatorServer},
    };

    use super::*;

    #[derive(Clone)]
    struct Seeds(String);

    macro_rules! coordinator {
        ($($rpc:ident($req:ident) -> $res:ident),* $(,)?) => {
            #[tonic::async_trait]
            impl coordinator_server::Coordinator for Seeds {
                $(async fn $rpc(&self, _: Request<x::$req>) -> std::result::Result<Response<x::$res>, Status> {
                    Err(Status::unimplemented(stringify!($rpc)))
                })*

                async fn get_discovery_consensus_node_record(
                    &self,
                    _: Request<x::GetDiscoveryConsensusNodeRecordRequest>,
                ) -> std::result::Result<Response<x::GetDiscoveryConsensusNodeRecordResponse>, Status> {
                    Ok(Response::new(x::GetDiscoveryConsensusNodeRecordResponse {
                        node_record: self.0.clone(),
                    }))
                }
            }
        };
    }

    coordinator! {
        create_node_records(CreateNodeRecordsRequest) -> CreateNodeRecordsResponse,
        list_stalled_execution_node_records(ListStalledExecutionNodeRecordsRequest) -> ListStalledExecutionNodeRecordsResponse,
        create_execution_node_record_status(CreateExecutionNodeRecordStatusRequest) -> CreateExecutionNodeRecordStatusResponse,
        coordinate_execution_node_records(CoordinateExecutionNodeRecordsRequest) -> CoordinateExecutionNodeRecordsResponse,
        list_stalled_consensus_node_records(ListStalledConsensusNodeRecordsRequest) -> ListStalledConsensusNodeRecordsResponse,
        create_consensus_node_record_status(CreateConsensusNodeRecordStatusRequest) -> CreateConsensusNodeRecordStatusResponse,
        create_consensus_node_record_statuses(CreateConsensusNodeRecordStatusesRequest) -> CreateConsensusNodeRecordStatusesResponse,
        coordinate_consensus_node_records(CoordinateConsensusNodeRecordsRequest) -> CoordinateConsensusNodeRecordsResponse,
        get_discovery_node_record(GetDiscoveryNodeRecordRequest) -> GetDiscoveryNodeRecordResponse,
        get_discovery_execution_node_record(GetDiscoveryExecutionNodeRecordRequest) -> GetDiscoveryExecutionNodeRecordResponse,
        get_cannon_location(GetCannonLocationRequest) -> GetCannonLocationResponse,
        upsert_cannon_location(UpsertCannonLocationRequest) -> UpsertCannonLocationResponse,
        get_relay_monitor_location(GetRelayMonitorLocationRequest) -> GetRelayMonitorLocationResponse,
        upsert_relay_monitor_location(UpsertRelayMonitorLocationRequest) -> UpsertRelayMonitorLocationResponse,
    }

    async fn serve(seeds: Seeds) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(
            Server::builder()
                .add_service(
                    CoordinatorServer::new(seeds)
                        .accept_compressed(CompressionEncoding::Gzip)
                        .send_compressed(CompressionEncoding::Gzip),
                )
                .serve_with_incoming(TcpIncoming::from(listener)),
        );
        address
    }

    fn enr(last_octet: u8) -> String {
        Enr::builder()
            .ip4(Ipv4Addr::new(198, 51, 100, last_octet))
            .udp4(30303)
            .tcp4(30303)
            .build(&CombinedKey::generate_secp256k1())
            .unwrap()
            .to_base64()
    }

    #[tokio::test(start_paused = true)]
    async fn coordinator_records_join_the_configured_boot_nodes() {
        let (boot, seed) = (enr(1), enr(2));
        let config = XatuConfig {
            address: serve(Seeds(seed.clone())).await,
            disc_v4: false,
            restart: Duration::from_secs(10),
            boot_nodes: vec![boot.clone()],
            ..XatuConfig::default()
        };
        let (found_tx, mut found_rx) = mpsc::channel(64);
        let cancel = CancellationToken::new();
        let v5 = Arc::new(DiscV5::new());
        start_p2p(&P2pKind::Xatu(config), &DiscV4::new(), &v5, &found_tx, &cancel).unwrap();

        let mut found = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(35), async {
            while let Some((record, _)) = found_rx.recv().await {
                found.push(record);
            }
        })
        .await;
        cancel.cancel();
        v5.stop().await;

        let seen = |r: &str| found.iter().filter(|f| *f == r).count();
        assert!(seen(&seed) >= 2, "{found:?}");
        assert!(seen(&boot) >= 3, "{found:?}");
    }
}
