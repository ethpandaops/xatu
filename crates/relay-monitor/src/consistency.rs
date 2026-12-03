use std::{num::NonZeroU32, sync::Arc, sync::LazyLock, time::Duration};

use anyhow::{Result, anyhow, bail};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use prometheus::GaugeVec;
use tokio::time::MissedTickBehavior;
use xatu_common::metrics::gauge_vec;
use xatu_proto::xatu::{
    RelayMonitorLocation, RelayMonitorLocationBidTrace, RelayMonitorLocationPayloadDelivered,
    RelayMonitorSlotMarker, RelayMonitorType, relay_monitor_location::Data,
};

use crate::{
    NAMESPACE,
    coordinator::Coordinator,
    monitor::Monitor,
    relay::{Params, RelayClient},
    wallclock::Wallclock,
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
    pub(crate) params: Params,
    pub(crate) current_slot: u64,
    pub(crate) target_slot: u64,
    pub(crate) batch_size: i64,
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
                    params: Params::from([
                        ("cursor", current.to_string()),
                        ("limit", self.batch_size.to_string()),
                        ("order", "desc".to_string()),
                    ]),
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
                    params: Params::from([
                        ("cursor", cursor.to_string()),
                        ("limit", limit.to_string()),
                        ("order", "desc".to_string()),
                    ]),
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
    let period = Duration::from_secs_f64(1.0 / consistency.rate_limit_per_relay);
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
        tokio::spawn(worker.run(coordinator.clone()));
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
                let processed = if *cursor {
                    self.try_process_batch(iter).await
                } else {
                    self.try_process_slot(iter).await
                };
                if processed {
                    break;
                }
            }
        }
    }

    async fn try_process_batch(&self, iter: &FillIterator) -> bool {
        let batch = match iter.next_batch().await {
            Ok(Some(b)) => b,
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
                    "Failed to get next batch"
                );
                return false;
            }
        };
        self.process_batch(iter, batch).await;
        true
    }

    async fn try_process_slot(&self, iter: &FillIterator) -> bool {
        let slot = match iter.next().await {
            Ok(Some(s)) => s,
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
                    "Failed to get next slot"
                );
                return false;
            }
        };
        self.process_slot(iter, slot).await;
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
    ) -> Result<Option<crate::monitor::FetchSummary>> {
        match iter.typ {
            RelayMonitorType::RelayMonitorBidTrace => self
                .monitor
                .fetch_bid_traces(&self.relay, params, None)
                .await
                .map_err(|e| anyhow!("failed to get bids batch: {e:#}")),
            RelayMonitorType::RelayMonitorPayloadDelivered => self
                .monitor
                .fetch_proposer_payload_delivered(&self.relay, params, None)
                .await
                .map_err(|e| anyhow!("failed to get proposer payload delivered batch: {e:#}")),
        }
    }

    async fn process_slot(&self, iter: &FillIterator, slot: u64) {
        self.record_position(iter, slot);
        macro_rules! log {
            ($level:ident, $($rest:tt)+) => {
                tracing::$level!(
                    slot,
                    event_type = iter.typ.as_str_name(),
                    process = iter.process.as_str(),
                    mode = "slot-by-slot",
                    relay = self.relay.name(),
                    component = COMPONENT,
                    $($rest)+
                )
            };
        }
        log!(debug, "Processing slot");
        tokio::select! {
            () = self.limiter.until_ready() => {}
            () = self.monitor.inflight.stopped() => return,
        }
        let Some(fetching) = self.monitor.inflight.begin() else {
            return;
        };
        let params = Params::from([("slot", slot.to_string())]);
        let fetched = self.fetch(iter, &params).await;
        drop(fetching);
        match fetched {
            Ok(Some(_)) => {}
            Ok(None) => return,
            Err(e) => {
                log!(error, error = format!("{e:#}"), "Failed to fetch slot data");
                return;
            }
        }
        if let Err(e) = iter.update_location(slot).await {
            log!(error, error = format!("{e:#}"), "Failed to update location");
        }
    }

    async fn process_batch(&self, iter: &FillIterator, batch: BatchRequest) {
        self.record_position(iter, batch.current_slot);
        macro_rules! log {
            ($level:ident, $($rest:tt)+) => {
                tracing::$level!(
                    current_slot = batch.current_slot,
                    target_slot = batch.target_slot,
                    event_type = iter.typ.as_str_name(),
                    process = iter.process.as_str(),
                    relay = self.relay.name(),
                    component = COMPONENT,
                    $($rest)+
                )
            };
        }
        log!(debug, "Processing batch");
        tokio::select! {
            () = self.limiter.until_ready() => {}
            () = self.monitor.inflight.stopped() => return,
        }
        let Some(fetching) = self.monitor.inflight.begin() else {
            return;
        };
        let fetched = self.fetch(iter, &batch.params).await;
        drop(fetching);
        let summary = match fetched {
            Ok(Some(s)) => s,
            Ok(None) => return,
            Err(e) => {
                log!(error, error = format!("{e:#}"), "Failed to fetch batch data");
                return;
            }
        };
        log!(
            debug,
            payloads_fetched = summary.count,
            highest_slot = summary.highest_slot,
            lowest_slot = summary.lowest_slot,
            "Batch fetch completed"
        );
        let count = summary.count as i64;
        let new_location = match iter.process {
            Process::ForwardFill => {
                if count > 0 {
                    summary.highest_slot
                } else {
                    (batch.current_slot + batch.batch_size as u64).min(batch.target_slot)
                }
            }
            Process::Backfill => {
                if count < batch.batch_size && summary.lowest_slot > batch.target_slot {
                    batch.target_slot
                } else if summary.lowest_slot > 0 {
                    summary.lowest_slot
                } else {
                    batch.target_slot
                }
            }
        };
        if let Err(e) = iter.update_location(new_location).await {
            log!(error, error = format!("{e:#}"), "Failed to update location");
        }
    }
}
