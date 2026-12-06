use std::{num::NonZeroU32, sync::Arc, sync::LazyLock};

use anyhow::{Result, anyhow, bail};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use prometheus::GaugeVec;
use tokio::time::MissedTickBehavior;
use tracing::Instrument;
use xatu_common::metrics::gauge_vec;
use xatu_ethereum::wallclock::Wallclock;
use xatu_proto::xatu::{
    RelayMonitorLocation, RelayMonitorLocationBidTrace, RelayMonitorLocationPayloadDelivered,
    RelayMonitorSlotMarker, RelayMonitorType, relay_monitor_location::Data,
};

use crate::{
    NAMESPACE,
    coordinator::Coordinator,
    monitor::Monitor,
    relay::{Params, RelayClient},
};

const COMPONENT: &str = "consistency_coordinator";

struct Metrics {
    current_slot: GaugeVec,
    lag: GaugeVec,
}

static METRICS: LazyLock<Metrics> = LazyLock::new(|| {
    let labels = &["process", "relay", "event_type", "network"];
    Metrics {
        current_slot: gauge_vec(
            &format!("{NAMESPACE}_consistency_current_slot"),
            "Current slot being processed",
            labels,
        ),
        lag: gauge_vec(
            &format!("{NAMESPACE}_consistency_lag"),
            "Number of slots behind (forward fill) or remaining (backfill)",
            labels,
        ),
    }
});

fn set_lag(process: Process, relay: &str, typ: RelayMonitorType, network: &str, lag: i64) {
    METRICS
        .lag
        .with_label_values(&[process.as_str(), relay, typ.as_str_name(), network])
        .set(lag.max(0) as f64);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Process {
    ForwardFill,
    Backfill,
}

impl Process {
    fn as_str(self) -> &'static str {
        match self {
            Process::ForwardFill => "forward_fill",
            Process::Backfill => "backfill",
        }
    }

    fn module(self) -> &'static str {
        match self {
            Process::ForwardFill => "relaymonitor/iterator/forward_fill",
            Process::Backfill => "relaymonitor/iterator/backfill",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Process::ForwardFill => "forward fill",
            Process::Backfill => "backfill",
        }
    }
}

pub(crate) struct BatchRequest {
    pub(crate) cursor: u64,
    pub(crate) current_slot: u64,
    pub(crate) target_slot: u64,
    pub(crate) batch_size: i64,
}

enum Next {
    Slot(u64),
    Batch(BatchRequest),
}

pub(crate) struct FillIterator {
    process: Process,
    typ: RelayMonitorType,
    network: String,
    client_name: String,
    relay: String,
    relay_name: String,
    coordinator: Coordinator,
    wallclock: Arc<Wallclock>,
    to_slot: u64,
    trail_distance: u64,
    batch_size: i64,
}

impl FillIterator {
    #[expect(
        clippy::too_many_arguments,
        reason = "each argument is an independent iterator setting"
    )]
    pub(crate) fn new(
        process: Process,
        typ: RelayMonitorType,
        network: &str,
        client_name: &str,
        relay_name: &str,
        coordinator: Coordinator,
        wallclock: Arc<Wallclock>,
        to_slot: u64,
        trail_distance: u64,
        batch_size: i64,
    ) -> Self {
        Self {
            process,
            typ,
            network: network.to_string(),
            client_name: client_name.to_string(),
            relay: relay_name.to_string(),
            relay_name: format!("{relay_name}:{}", process.as_str()),
            coordinator,
            wallclock,
            to_slot,
            trail_distance,
            batch_size,
        }
    }

    fn head_minus_trail(&self) -> Option<u64> {
        let current = self.wallclock.current_slot();
        (current > self.trail_distance).then(|| current - self.trail_distance)
    }

    async fn location_slot(&self) -> Result<Option<u64>> {
        let location = self
            .coordinator
            .get_relay_monitor_location(self.typ, &self.network, &self.client_name, &self.relay_name)
            .await
            .map_err(|e| anyhow!("failed to get relay monitor location: {e}"))?;
        let Some(location) = location else {
            return Ok(None);
        };
        let marker = match (self.typ, location.data) {
            (RelayMonitorType::RelayMonitorBidTrace, Some(Data::BidTrace(d))) => d.slot_marker,
            (RelayMonitorType::RelayMonitorPayloadDelivered, Some(Data::PayloadDelivered(d))) => {
                d.slot_marker
            }
            (RelayMonitorType::RelayMonitorBidTrace, _) => {
                bail!("failed to get slot from location: bid trace data is nil")
            }
            (RelayMonitorType::RelayMonitorPayloadDelivered, _) => {
                bail!("failed to get slot from location: payload delivered data is nil")
            }
        };
        Ok(Some(match marker {
            Some(m) => m.current_slot,
            None => match self.process {
                Process::Backfill => self.wallclock.current_slot(),
                Process::ForwardFill => self.head_minus_trail().unwrap_or(0),
            },
        }))
    }

    async fn backfill_position(&self) -> Result<Option<u64>> {
        let current = match self.location_slot().await? {
            Some(slot) => slot,
            None => self.wallclock.current_slot(),
        };
        if current <= self.to_slot {
            tracing::debug!(
                relay = %self.relay,
                component = COMPONENT,
                module = self.process.module(),
                relay_monitor_type = self.typ.as_str_name(),
                "Backfill complete"
            );
            return Ok(None);
        }
        Ok(Some(current))
    }

    async fn forward_position(&self) -> Result<Option<(u64, u64)>> {
        let Some(target) = self.head_minus_trail() else {
            return Ok(None);
        };
        let current = match self.location_slot().await? {
            Some(slot) => slot,
            None => target.saturating_sub(1),
        };
        if current >= target {
            return Ok(None);
        }
        Ok(Some((current, target)))
    }

    pub(crate) async fn next(&self) -> Result<Option<u64>> {
        Ok(match self.process {
            Process::Backfill => self.backfill_position().await?.map(|s| s - 1),
            Process::ForwardFill => self.forward_position().await?.map(|(current, _)| current + 1),
        })
    }

    pub(crate) async fn next_batch(&self) -> Result<Option<BatchRequest>> {
        match self.process {
            Process::Backfill => {
                let Some(current) = self.backfill_position().await? else {
                    return Ok(None);
                };
                Ok(Some(BatchRequest {
                    cursor: current,
                    current_slot: current,
                    target_slot: self.to_slot,
                    batch_size: self.batch_size,
                }))
            }
            Process::ForwardFill => {
                let Some((current, target)) = self.forward_position().await? else {
                    return Ok(None);
                };
                let gap = target - current;
                let mut limit = self.batch_size;
                if gap < self.batch_size as u64 {
                    let dynamic = (gap as i64 * 3).max(10);
                    if dynamic < self.batch_size {
                        limit = dynamic;
                    }
                }
                let cursor = (current + self.batch_size as u64).min(target);
                Ok(Some(BatchRequest {
                    cursor,
                    current_slot: current,
                    target_slot: target,
                    batch_size: limit,
                }))
            }
        }
    }

    pub(crate) async fn update_location(&self, slot: u64) -> Result<()> {
        tracing::debug!(
            slot,
            relay = %self.relay,
            component = COMPONENT,
            module = self.process.module(),
            relay_monitor_type = self.typ.as_str_name(),
            "Updating {} location",
            self.process.label()
        );
        let marker = Some(RelayMonitorSlotMarker { current_slot: slot });
        let data = match self.typ {
            RelayMonitorType::RelayMonitorBidTrace => {
                Data::BidTrace(RelayMonitorLocationBidTrace { slot_marker: marker })
            }
            RelayMonitorType::RelayMonitorPayloadDelivered => {
                Data::PayloadDelivered(RelayMonitorLocationPayloadDelivered { slot_marker: marker })
            }
        };
        self.coordinator
            .upsert_relay_monitor_location(RelayMonitorLocation {
                meta_network_name: self.network.clone(),
                meta_client_name: self.client_name.clone(),
                relay_name: self.relay_name.clone(),
                r#type: self.typ as i32,
                data: Some(data),
            })
            .await
    }
}

struct Worker {
    monitor: Arc<Monitor>,
    relay: Arc<RelayClient>,
    limiter: DefaultDirectRateLimiter,
    network: String,
}

pub(crate) fn start(monitor: &Arc<Monitor>, coordinator: &Coordinator) -> Result<()> {
    let Some(consistency) = monitor.config.consistency.clone() else {
        tracing::info!("Consistency processes are disabled");
        return Ok(());
    };
    tracing::info!("Starting consistency processes");
    LazyLock::force(&METRICS);
    if consistency.check_every_duration.is_zero() {
        bail!(
            "invalid checkEveryDuration: must be positive, got {:?}",
            consistency.check_every_duration
        );
    }
    let period = consistency.request_interval()?;
    for relay in &monitor.relays {
        let quota = Quota::with_period(period)
            .unwrap_or_else(|| Quota::per_second(NonZeroU32::MAX))
            .allow_burst(NonZeroU32::MIN);
        let worker = Worker {
            monitor: monitor.clone(),
            relay: relay.clone(),
            limiter: RateLimiter::direct(quota),
            network: monitor.config.ethereum.network.clone(),
        };
        tokio::spawn(xatu_common::logging::in_task_context(
            worker.run(coordinator.clone()),
        ));
    }
    Ok(())
}

impl Worker {
    fn iterator(&self, coordinator: &Coordinator, process: Process, typ: RelayMonitorType) -> FillIterator {
        let c = self.monitor.config.consistency.clone().unwrap_or_default();
        let batch_size = match self.relay.max_batch_limit() {
            l if l > 0 => l,
            _ => c.batch_size,
        };
        FillIterator::new(
            process,
            typ,
            &self.network,
            &self.monitor.config.name,
            self.relay.name(),
            coordinator.clone(),
            self.monitor.wallclock.clone(),
            c.backfill.as_ref().map_or(0, |b| b.to_slot),
            c.forward_fill.as_ref().map_or(0, |f| f.trail_distance),
            batch_size,
        )
    }

    async fn run(self, coordinator: Coordinator) {
        let consistency = self.monitor.config.consistency.clone().unwrap_or_default();
        let payloads = self.monitor.config.fetch_proposer_payload_delivered();
        let supports_bid_cursor = self.relay.supports_bid_trace_cursor();
        let supports_payload_cursor = self.relay.supports_payload_cursor();
        if !supports_bid_cursor {
            tracing::info!(
                relay = self.relay.name(),
                component = COMPONENT,
                "Relay does not support cursor for bid traces - using slot-by-slot fetching"
            );
        }
        if !supports_payload_cursor {
            tracing::info!(
                relay = self.relay.name(),
                component = COMPONENT,
                "Relay does not support cursor for payloads - using slot-by-slot fetching"
            );
        }
        let mut order: Vec<(FillIterator, bool)> = Vec::new();
        let forward = consistency.forward_fill_enabled();
        let backfill = consistency.backfill_enabled();
        let bid = RelayMonitorType::RelayMonitorBidTrace;
        let payload = RelayMonitorType::RelayMonitorPayloadDelivered;
        if forward && payloads {
            order.push((
                self.iterator(&coordinator, Process::ForwardFill, payload),
                supports_payload_cursor,
            ));
        }
        if backfill && payloads {
            order.push((
                self.iterator(&coordinator, Process::Backfill, payload),
                supports_payload_cursor,
            ));
        }
        if forward {
            order.push((
                self.iterator(&coordinator, Process::ForwardFill, bid),
                supports_bid_cursor,
            ));
        }
        if backfill {
            order.push((
                self.iterator(&coordinator, Process::Backfill, bid),
                supports_bid_cursor,
            ));
        }
        tracing::info!(
            relay = self.relay.name(),
            component = COMPONENT,
            "Starting consistency coordinator"
        );
        let mut ticker = tokio::time::interval(consistency.check_every_duration);
        ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => {}
                () = self.monitor.inflight.stopped() => return,
            }
            for (iter, cursor) in &order {
                if self.try_process(iter, *cursor).await {
                    break;
                }
            }
        }
    }

    async fn try_process(&self, iter: &FillIterator, cursor: bool) -> bool {
        let (next, what) = if cursor {
            (iter.next_batch().await.map(|b| b.map(Next::Batch)), "batch")
        } else {
            (iter.next().await.map(|s| s.map(Next::Slot)), "slot")
        };
        match next {
            Ok(Some(Next::Batch(batch))) => self.process_batch(iter, batch).await,
            Ok(Some(Next::Slot(slot))) => self.process_slot(iter, slot).await,
            Ok(None) => {
                set_lag(iter.process, self.relay.name(), iter.typ, &self.network, 0);
                return false;
            }
            Err(e) => {
                tracing::error!(
                    error = format!("{e:#}"),
                    event_type = iter.typ.as_str_name(),
                    process = iter.process.as_str(),
                    relay = self.relay.name(),
                    component = COMPONENT,
                    "Failed to get next {what}"
                );
                return false;
            }
        }
        true
    }

    fn record_position(&self, iter: &FillIterator, slot: u64) {
        METRICS
            .current_slot
            .with_label_values(&[
                iter.process.as_str(),
                self.relay.name(),
                iter.typ.as_str_name(),
                &self.network,
            ])
            .set(slot as f64);
        let consistency = self.monitor.config.consistency.as_ref();
        let lag = match iter.process {
            Process::ForwardFill => {
                let current = self.monitor.wallclock.current_slot();
                let max = match consistency.and_then(|c| c.forward_fill.as_ref()) {
                    Some(f) if current > f.trail_distance => current - f.trail_distance,
                    _ => current,
                };
                max as i64 - slot as i64
            }
            Process::Backfill => consistency
                .and_then(|c| c.backfill.as_ref())
                .map_or(0, |b| slot as i64 - b.to_slot as i64),
        };
        set_lag(iter.process, self.relay.name(), iter.typ, &self.network, lag);
    }

    async fn fetch(
        &self,
        iter: &FillIterator,
        params: &Params,
        newer_than: Option<u64>,
    ) -> Result<Option<crate::monitor::FetchSummary>> {
        tokio::select! {
            () = self.limiter.until_ready() => {}
            () = self.monitor.inflight.stopped() => return Ok(None),
        }
        let Some(_fetching) = self.monitor.inflight.begin() else {
            return Ok(None);
        };
        match iter.typ {
            RelayMonitorType::RelayMonitorBidTrace => self
                .monitor
                .fetch_bid_traces(&self.relay, params, None)
                .await
                .map_err(|e| anyhow!("failed to get bids batch: {e:#}")),
            RelayMonitorType::RelayMonitorPayloadDelivered => self
                .monitor
                .fetch_proposer_payload_delivered(&self.relay, params, None, newer_than)
                .await
                .map_err(|e| anyhow!("failed to get proposer payload delivered batch: {e:#}")),
        }
    }

    async fn process_slot(&self, iter: &FillIterator, slot: u64) {
        self.record_position(iter, slot);
        let log = xatu_common::log_context!(
            slot,
            event_type = iter.typ.as_str_name(),
            process = iter.process.as_str(),
            mode = "slot-by-slot",
            relay = self.relay.name(),
            component = COMPONENT,
        );
        self.fetch_slot(iter, slot).instrument(log).await;
    }

    async fn fetch_slot(&self, iter: &FillIterator, slot: u64) {
        tracing::debug!("Processing slot");
        let params = Params::from([("slot", slot.to_string())]);
        match self.fetch(iter, &params, None).await {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(e) => {
                tracing::error!(error = format!("{e:#}"), "Failed to fetch slot data");
                return;
            }
        }
        if let Err(e) = iter.update_location(slot).await {
            tracing::error!(error = format!("{e:#}"), "Failed to update location");
        }
    }

    async fn process_batch(&self, iter: &FillIterator, batch: BatchRequest) {
        self.record_position(iter, batch.current_slot);
        let log = xatu_common::log_context!(
            current_slot = batch.current_slot,
            target_slot = batch.target_slot,
            event_type = iter.typ.as_str_name(),
            process = iter.process.as_str(),
            relay = self.relay.name(),
            component = COMPONENT,
        );
        self.fetch_batch(iter, &batch).instrument(log).await;
    }

    async fn fetch_batch(&self, iter: &FillIterator, batch: &BatchRequest) {
        tracing::debug!("Processing batch");
        let new_location = match iter.process {
            Process::ForwardFill => {
                let mut page = batch.cursor;
                loop {
                    let Some(summary) = self.fetch_page(iter, batch, page).await else {
                        return;
                    };
                    if (summary.count as i64) < batch.batch_size || summary.lowest_slot <= batch.current_slot
                    {
                        break;
                    }
                    let next = if summary.lowest_slot < page {
                        summary.lowest_slot
                    } else {
                        summary.lowest_slot - 1
                    };
                    if next <= batch.current_slot || next >= page {
                        break;
                    }
                    page = next;
                }
                batch.cursor
            }
            Process::Backfill => {
                let Some(summary) = self.fetch_page(iter, batch, batch.cursor).await else {
                    return;
                };
                if summary.count == 0 {
                    batch.target_slot
                } else if (summary.count as i64) < batch.batch_size {
                    summary.lowest_slot.min(batch.target_slot)
                } else if summary.lowest_slot < batch.cursor {
                    summary.lowest_slot
                } else {
                    batch.cursor.saturating_sub(1)
                }
            }
        };
        if let Err(e) = iter.update_location(new_location).await {
            tracing::error!(error = format!("{e:#}"), "Failed to update location");
        }
    }

    async fn fetch_page(
        &self,
        iter: &FillIterator,
        batch: &BatchRequest,
        cursor: u64,
    ) -> Option<crate::monitor::FetchSummary> {
        let params = Params::from([
            ("cursor", cursor.to_string()),
            ("limit", batch.batch_size.to_string()),
            ("order", "desc".to_string()),
        ]);
        let newer_than = (iter.process == Process::ForwardFill).then_some(batch.current_slot);
        match self.fetch(iter, &params, newer_than).await {
            Ok(Some(summary)) => {
                tracing::debug!(
                    payloads_fetched = summary.count,
                    highest_slot = summary.highest_slot,
                    lowest_slot = summary.lowest_slot,
                    "Batch fetch completed"
                );
                Some(summary)
            }
            Ok(None) => None,
            Err(e) => {
                tracing::error!(error = format!("{e:#}"), "Failed to fetch batch data");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{Mutex, atomic::AtomicI64},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use axum::{Json, Router, extract::Query, routing::get};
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
    use crate::{
        config::{Config, ConsistencyConfig, CoordinatorConfig, ForwardFillConfig},
        testutil::{Recorder, bid, relay, serve},
    };

    #[derive(Clone, Default)]
    struct Locations(Arc<Mutex<Option<RelayMonitorLocation>>>);

    impl Locations {
        fn slot(&self) -> Option<u64> {
            match self.0.lock().unwrap().as_ref()?.data.as_ref()? {
                Data::BidTrace(d) => d.slot_marker.map(|m| m.current_slot),
                Data::PayloadDelivered(d) => d.slot_marker.map(|m| m.current_slot),
            }
        }
    }

    macro_rules! coordinator {
        ($($rpc:ident($req:ident) -> $res:ident),* $(,)?) => {
            #[tonic::async_trait]
            impl coordinator_server::Coordinator for Locations {
                $(async fn $rpc(&self, _: Request<x::$req>) -> std::result::Result<Response<x::$res>, Status> {
                    Err(Status::unimplemented(stringify!($rpc)))
                })*

                async fn get_relay_monitor_location(
                    &self,
                    _: Request<x::GetRelayMonitorLocationRequest>,
                ) -> std::result::Result<Response<x::GetRelayMonitorLocationResponse>, Status> {
                    let location = self.0.lock().unwrap().clone();
                    Ok(Response::new(x::GetRelayMonitorLocationResponse { location }))
                }

                async fn upsert_relay_monitor_location(
                    &self,
                    request: Request<x::UpsertRelayMonitorLocationRequest>,
                ) -> std::result::Result<Response<x::UpsertRelayMonitorLocationResponse>, Status> {
                    *self.0.lock().unwrap() = request.into_inner().location;
                    Ok(Response::new(x::UpsertRelayMonitorLocationResponse {}))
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
        get_discovery_consensus_node_record(GetDiscoveryConsensusNodeRecordRequest) -> GetDiscoveryConsensusNodeRecordResponse,
        get_cannon_location(GetCannonLocationRequest) -> GetCannonLocationResponse,
        upsert_cannon_location(UpsertCannonLocationRequest) -> UpsertCannonLocationResponse,
    }

    async fn coordinator(locations: &Locations) -> Coordinator {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(
            Server::builder()
                .add_service(
                    CoordinatorServer::new(locations.clone())
                        .accept_compressed(CompressionEncoding::Gzip)
                        .send_compressed(CompressionEncoding::Gzip),
                )
                .serve_with_incoming(TcpIncoming::from(listener)),
        );
        Coordinator::new(&CoordinatorConfig {
            address,
            ..CoordinatorConfig::default()
        })
        .unwrap()
    }

    const BIDS: &str = "/relay/v1/data/bidtraces/builder_blocks_received";
    const PAYLOADS: &str = "/relay/v1/data/bidtraces/proposer_payload_delivered";

    async fn relay_with(path: &str, slots: Vec<(u64, usize)>) -> String {
        let entries: Vec<(u64, String)> = slots
            .into_iter()
            .flat_map(|(slot, count)| (0..count).map(move |i| (slot, format!("0x{slot:060x}{i:04x}"))))
            .collect();
        serve(Router::new().route(
            path,
            get(move |Query(q): Query<HashMap<String, String>>| {
                let cursor: u64 = q.get("cursor").and_then(|c| c.parse().ok()).unwrap_or(u64::MAX);
                let limit: usize = q.get("limit").and_then(|l| l.parse().ok()).unwrap_or(usize::MAX);
                let mut page: Vec<&(u64, String)> =
                    entries.iter().filter(|(slot, _)| *slot <= cursor).collect();
                page.sort_by_key(|(slot, _)| std::cmp::Reverse(*slot));
                let page: Vec<serde_json::Value> = page
                    .into_iter()
                    .take(limit)
                    .map(|(slot, hash)| bid(*slot, hash))
                    .collect();
                async move { Json(page) }
            }),
        ))
        .await
    }

    struct ForwardFill {
        locations: Locations,
        recorder: Arc<Recorder>,
        target: u64,
    }

    const START: u64 = 900;
    const TRAIL: u64 = 4;

    async fn forward_fill(relay_url: &str, typ: RelayMonitorType) -> ForwardFill {
        let head = 1_000;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let genesis = now - head * 12 - 6;
        let locations = Locations::default();
        let slot_marker = Some(RelayMonitorSlotMarker { current_slot: START });
        let payloads = typ == RelayMonitorType::RelayMonitorPayloadDelivered;
        *locations.0.lock().unwrap() = Some(RelayMonitorLocation {
            r#type: typ as i32,
            data: Some(if payloads {
                Data::PayloadDelivered(RelayMonitorLocationPayloadDelivered { slot_marker })
            } else {
                Data::BidTrace(RelayMonitorLocationBidTrace { slot_marker })
            }),
            ..RelayMonitorLocation::default()
        });
        let mut config = Config {
            name: "test".into(),
            fetch_proposer_payload_delivered: Some(payloads),
            consistency: Some(ConsistencyConfig {
                check_every_duration: Duration::from_secs(1),
                rate_limit_per_relay: 1e9,
                batch_size: 10,
                backfill: None,
                forward_fill: Some(ForwardFillConfig {
                    enabled: true,
                    trail_distance: TRAIL,
                }),
            }),
            ..Config::default()
        };
        config.ethereum.network = "mainnet".into();
        let recorder = Arc::new(Recorder::default());
        let monitor = Arc::new(Monitor::new(
            config,
            "test".into(),
            Arc::new(Wallclock::new(genesis, Duration::from_secs(12), 32)),
            vec![relay(relay_url)],
            vec![recorder.clone()],
            Arc::new(AtomicI64::new(0)),
        ));
        start(&monitor, &coordinator(&locations).await).unwrap();
        ForwardFill {
            locations,
            recorder,
            target: monitor.wallclock.current_slot() - TRAIL,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn forward_fill_pages_down_to_its_location_before_moving_it() {
        let url = relay_with(BIDS, (START - 5..=1_000).map(|slot| (slot, 3)).collect()).await;
        let fill = forward_fill(&url, RelayMonitorType::RelayMonitorBidTrace).await;

        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if fill.locations.slot() == Some(fill.target) {
                break;
            }
        }

        assert_eq!(fill.locations.slot(), Some(fill.target));
        let published = fill.recorder.names().len() as u64;
        assert!(
            published >= (fill.target - START) * 3,
            "{published} bids published for slots {START}..={}",
            fill.target
        );
    }

    #[tokio::test(start_paused = true)]
    async fn forward_fill_moves_on_when_the_relay_ignores_the_cursor() {
        let newest: Vec<serde_json::Value> = (991..=1_000)
            .rev()
            .map(|slot| bid(slot, &format!("0x{slot:064x}")))
            .collect();
        let url = serve(Router::new().route(
            "/relay/v1/data/bidtraces/builder_blocks_received",
            get(move || async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                Json(newest)
            }),
        ))
        .await;
        let fill = forward_fill(&url, RelayMonitorType::RelayMonitorBidTrace).await;

        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if fill.locations.slot() == Some(fill.target) {
                break;
            }
        }

        assert_eq!(fill.locations.slot(), Some(fill.target));
    }

    #[tokio::test(start_paused = true)]
    async fn forward_fill_after_a_restart_publishes_only_payloads_above_its_location() {
        let url = relay_with(PAYLOADS, (START - 30..=1_000).map(|slot| (slot, 1)).collect()).await;
        let fill = forward_fill(&url, RelayMonitorType::RelayMonitorPayloadDelivered).await;

        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if fill.locations.slot() == Some(fill.target) {
                break;
            }
        }

        assert_eq!(fill.locations.slot(), Some(fill.target));
        let mut published = fill.recorder.payload_slots();
        published.sort_unstable();
        assert_eq!(published, (START + 1..=fill.target).collect::<Vec<_>>());
    }

    #[tokio::test(start_paused = true)]
    async fn forward_fill_moves_on_when_only_older_slots_have_bids() {
        let url = relay_with(BIDS, vec![(START - 50, 1)]).await;
        let fill = forward_fill(&url, RelayMonitorType::RelayMonitorBidTrace).await;

        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if fill.locations.slot() == Some(fill.target) {
                break;
            }
        }

        assert_eq!(fill.locations.slot(), Some(fill.target));
    }
}
