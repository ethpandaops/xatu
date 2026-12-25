use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, SystemTime},
};

use anyhow::Result;
use parking_lot::Mutex;
use prometheus::CounterVec;
use tokio::time::Instant;
use tokio_util::{
    sync::{CancellationToken, DropGuard},
    task::{TaskTracker, task_tracker::TaskTrackerToken},
};
use xatu_common::{
    metrics::counter_vec,
    output::{Sink, SinkErrorLimiter, send_to_sinks},
    version,
};
use xatu_ethereum::wallclock::Wallclock;
use xatu_proto::{
    pbjson_types::Int64Value,
    xatu::{
        ClientMeta, DecoratedEvent, ModuleName,
        client_meta::{
            AdditionalData, AdditionalMevRelayBidTraceBuilderBlockSubmissionData,
            AdditionalMevRelayPayloadDeliveredData, AdditionalMevRelayValidatorRegistrationData, Ethereum,
            ethereum::{Consensus, Execution, Network},
        },
        decorated_event::Data,
        event::Name,
        mevrelay::{BidTrace, ProposerPayloadDelivered, Relay, ValidatorRegistration},
    },
};

use crate::{
    NAMESPACE,
    config::Config,
    ethereum::Validator,
    relay::{Params, RelayClient},
};

static DECORATED_EVENTS: LazyLock<CounterVec> = LazyLock::new(|| {
    counter_vec(
        &format!("{NAMESPACE}_decorated_event_total"),
        "Total number of decorated events received",
        &["type"],
    )
});

const DUPLICATE_TTL: Duration = Duration::from_mins(13);
const SEEN_PAYLOADS_PER_RELAY: usize = 7 * 24 * 60 * 60 / 12;

pub(crate) struct FetchSummary {
    pub(crate) highest_slot: u64,
    pub(crate) lowest_slot: u64,
    pub(crate) count: usize,
}

pub(crate) struct Monitor {
    pub(crate) config: Config,
    pub(crate) id: String,
    pub(crate) wallclock: Arc<Wallclock>,
    pub(crate) relays: Vec<Arc<RelayClient>>,
    pub(crate) inflight: Inflight,
    clock_drift_nanos: Arc<AtomicI64>,
    sinks: Vec<Arc<dyn Sink>>,
    suppress: Vec<SinkErrorLimiter>,
    seen_bids: HashMap<String, BidCache>,
    seen_payloads: HashMap<String, PayloadCache>,
}

#[derive(Default)]
pub(crate) struct Inflight {
    stop: CancellationToken,
    fetches: TaskTracker,
}

impl Inflight {
    pub(crate) fn begin(&self) -> Option<TaskTrackerToken> {
        let token = self.fetches.token();
        (!self.fetches.is_closed()).then_some(token)
    }

    pub(crate) async fn stopped(&self) {
        self.stop.cancelled().await;
    }

    pub(crate) fn stop_on_drop(&self) -> DropGuard {
        self.stop.clone().drop_guard()
    }

    pub(crate) async fn drain(&self) {
        self.fetches.close();
        self.stop.cancel();
        self.fetches.wait().await;
    }
}

type SeenMap = HashMap<(u64, BlockHash), Instant, foldhash::fast::RandomState>;

struct BidCache {
    state: Mutex<Generations>,
}

struct Generations {
    rotated_at: Instant,
    current: SeenMap,
    previous: SeenMap,
}

impl BidCache {
    fn new() -> Self {
        Self {
            state: Mutex::new(Generations {
                rotated_at: Instant::now(),
                current: SeenMap::default(),
                previous: SeenMap::default(),
            }),
        }
    }

    fn insert(&self, key: (u64, BlockHash)) -> bool {
        let now = Instant::now();
        let fresh = |last: Instant| now.duration_since(last) < DUPLICATE_TTL;
        let mut g = self.state.lock();
        let expired = (now.duration_since(g.rotated_at) >= DUPLICATE_TTL).then(|| {
            g.rotated_at = now;
            let current = std::mem::take(&mut g.current);
            std::mem::replace(&mut g.previous, current)
        });
        let new = if let Some(last) = g.current.get_mut(&key) {
            !fresh(std::mem::replace(last, now))
        } else {
            let seen = g.previous.remove(&key).is_some_and(fresh);
            g.current.insert(key, now);
            !seen
        };
        drop(g);
        drop(expired);
        new
    }
}

struct PayloadCache {
    capacity: usize,
    state: Mutex<SeenPayloads>,
}

#[derive(Default)]
struct SeenPayloads {
    len: usize,
    by_slot: BTreeMap<u64, Vec<BlockHash>>,
}

impl PayloadCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            state: Mutex::default(),
        }
    }

    fn insert(&self, slot: u64, block_hash: BlockHash) -> bool {
        let mut seen = self.state.lock();
        let hashes = seen.by_slot.entry(slot).or_default();
        if hashes.contains(&block_hash) {
            return false;
        }
        hashes.push(block_hash);
        seen.len += 1;
        while seen.len > self.capacity {
            let Some((_, evicted)) = seen.by_slot.pop_first() else {
                break;
            };
            seen.len -= evicted.len();
        }
        true
    }
}

#[derive(Hash, PartialEq, Eq)]
enum BlockHash {
    Hex([u8; 32]),
    Other(Box<str>),
}

impl BlockHash {
    fn new(s: &str) -> Self {
        let mut bytes = [0u8; 32];
        let canonical = s.strip_prefix("0x").is_some_and(|h| {
            h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                && hex::decode_to_slice(h, &mut bytes).is_ok()
        });
        if canonical {
            Self::Hex(bytes)
        } else {
            Self::Other(s.into())
        }
    }
}

impl Monitor {
    pub(crate) fn new(
        config: Config,
        id: String,
        wallclock: Arc<Wallclock>,
        relays: Vec<Arc<RelayClient>>,
        sinks: Vec<Arc<dyn Sink>>,
        clock_drift_nanos: Arc<AtomicI64>,
    ) -> Self {
        let seen_bids = relays
            .iter()
            .map(|r| (r.name().to_string(), BidCache::new()))
            .collect();
        let seen_payloads = relays
            .iter()
            .map(|r| (r.name().to_string(), PayloadCache::new(SEEN_PAYLOADS_PER_RELAY)))
            .collect();
        let suppress = sinks.iter().map(|_| SinkErrorLimiter::default()).collect();
        Self {
            config,
            id,
            wallclock,
            relays,
            inflight: Inflight::default(),
            clock_drift_nanos,
            sinks,
            suppress,
            seen_bids,
            seen_payloads,
        }
    }

    fn drift_nanos(&self) -> i64 {
        self.clock_drift_nanos.load(Ordering::Relaxed)
    }

    fn with_drift(t: SystemTime, drift_nanos: i64) -> SystemTime {
        let abs = Duration::from_nanos(drift_nanos.unsigned_abs());
        if drift_nanos >= 0 { t + abs } else { t - abs }
    }

    fn is_new(seen: &HashMap<String, BidCache>, relay: &str, slot: u64, block_hash: &str) -> bool {
        seen.get(relay)
            .is_none_or(|cache| cache.insert((slot, BlockHash::new(block_hash))))
    }

    fn client_meta(&self, drift_nanos: i64, additional_data: AdditionalData) -> ClientMeta {
        ClientMeta {
            clock_drift: (drift_nanos / 1_000_000) as u64,
            clock_drift_ms: Some(Int64Value {
                value: drift_nanos / 1_000_000,
            }),
            ethereum: Some(Ethereum {
                network: Some(Network {
                    name: self.config.ethereum.network.clone(),
                    id: 0,
                }),
                execution: Some(Execution::default()),
                consensus: Some(Consensus::default()),
            }),
            labels: self.config.labels.clone(),
            additional_data: Some(additional_data),
            ..version::client_meta(&self.config.name, &self.id, ModuleName::RelayMonitor)
        }
    }

    fn decorated_event(
        &self,
        name: Name,
        at: SystemTime,
        additional: AdditionalData,
        data: Data,
    ) -> DecoratedEvent {
        let drift = self.drift_nanos();
        DecoratedEvent::new(
            name,
            Self::with_drift(at, drift),
            self.client_meta(drift, additional),
            data,
        )
    }

    pub(crate) async fn publish(&self, name: Name, events: Vec<Arc<DecoratedEvent>>) {
        if events.is_empty() {
            return;
        }
        let event_type = name.as_str_name();
        DECORATED_EVENTS
            .with_label_values(&[event_type])
            .inc_by(events.len() as f64);
        for event in events {
            send_to_sinks(&self.sinks, &self.suppress, &event, event_type).await;
        }
    }

    async fn unless_stopped<T>(&self, request: impl Future<Output = T>) -> Option<T> {
        tokio::select! {
            out = request => Some(out),
            () = self.inflight.stopped() => None,
        }
    }

    fn relay_proto(relay: &RelayClient) -> Relay {
        Relay {
            name: Some(relay.name().to_string().into()),
            url: Some(relay.url().to_string().into()),
        }
    }

    fn timing(&self, slot: u64, requested_at: SystemTime, response_at: SystemTime) -> Timing {
        let w = &self.wallclock;
        let wallclock_slot = w.slot_at(requested_at);
        let start = w.slot_start(wallclock_slot);
        let ms = |t: SystemTime| t.duration_since(start).unwrap_or_default().as_millis() as u64;
        Timing {
            slot: w.slot_v2(slot, true),
            epoch: w.epoch_v2(w.epoch_of_slot(slot)),
            wallclock_slot: w.slot_v2(wallclock_slot, true),
            wallclock_epoch: w.epoch_v2(w.epoch_at(requested_at)),
            requested_at_slot_time: ms(requested_at),
            response_at_slot_time: ms(response_at),
        }
    }

    pub(crate) async fn fetch_bid_traces(
        &self,
        relay: &RelayClient,
        params: &Params,
        fixed_slot: Option<u64>,
    ) -> Result<Option<FetchSummary>> {
        let requested_at = SystemTime::now();
        let Some(bids) = self.unless_stopped(relay.get_bids(params)).await else {
            return Ok(None);
        };
        let bids = bids?;
        let response_at = SystemTime::now();
        let mut summary = FetchSummary {
            highest_slot: 0,
            lowest_slot: if bids.is_empty() { 0 } else { u64::MAX },
            count: bids.len(),
        };
        let mut events = Vec::with_capacity(bids.len());
        for bid in bids {
            let bid_slot = bid.slot.map_or(0, |s| s.value);
            summary.highest_slot = summary.highest_slot.max(bid_slot);
            summary.lowest_slot = summary.lowest_slot.min(bid_slot);
            let slot = fixed_slot.unwrap_or(bid_slot);
            let block_hash = bid.block_hash.as_ref().map_or("", |h| h.value.as_str());
            if !Self::is_new(&self.seen_bids, relay.name(), slot, block_hash) {
                continue;
            }
            events.push(Arc::new(self.bid_trace_event(
                relay,
                slot,
                bid,
                requested_at,
                response_at,
            )));
        }
        self.publish(Name::MevRelayBidTraceBuilderBlockSubmission, events)
            .await;
        Ok(Some(summary))
    }

    fn bid_trace_event(
        &self,
        relay: &RelayClient,
        slot: u64,
        bid: BidTrace,
        requested_at: SystemTime,
        response_at: SystemTime,
    ) -> DecoratedEvent {
        let t = self.timing(slot, requested_at, response_at);
        let additional = AdditionalData::MevRelayBidTraceBuilderBlockSubmission(
            AdditionalMevRelayBidTraceBuilderBlockSubmissionData {
                relay: Some(Self::relay_proto(relay)),
                slot: Some(t.slot),
                wallclock_slot: Some(t.wallclock_slot),
                epoch: Some(t.epoch),
                wallclock_epoch: Some(t.wallclock_epoch),
                requested_at_slot_time: Some(t.requested_at_slot_time.into()),
                response_at_slot_time: Some(t.response_at_slot_time.into()),
            },
        );
        self.decorated_event(
            Name::MevRelayBidTraceBuilderBlockSubmission,
            requested_at,
            additional,
            Data::MevRelayBidTraceBuilderBlockSubmission(bid),
        )
    }

    pub(crate) async fn fetch_proposer_payload_delivered(
        &self,
        relay: &RelayClient,
        params: &Params,
        fixed_slot: Option<u64>,
        newer_than: Option<u64>,
    ) -> Result<Option<FetchSummary>> {
        let requested_at = SystemTime::now();
        let Some(payloads) = self
            .unless_stopped(relay.get_proposer_payload_delivered(params))
            .await
        else {
            return Ok(None);
        };
        let payloads = payloads?;
        let response_at = SystemTime::now();
        let mut summary = FetchSummary {
            highest_slot: 0,
            lowest_slot: if payloads.is_empty() { 0 } else { u64::MAX },
            count: payloads.len(),
        };
        let mut events = Vec::with_capacity(payloads.len());
        for payload in payloads {
            let payload_slot = payload.slot.map_or(0, |s| s.value);
            summary.highest_slot = summary.highest_slot.max(payload_slot);
            summary.lowest_slot = summary.lowest_slot.min(payload_slot);
            if newer_than.is_some_and(|after| payload_slot <= after) {
                continue;
            }
            let block_hash = payload.block_hash.as_ref().map_or("", |h| h.value.as_str());
            let new = self
                .seen_payloads
                .get(relay.name())
                .is_none_or(|cache| cache.insert(payload_slot, BlockHash::new(block_hash)));
            if !new {
                continue;
            }
            events.push(Arc::new(self.payload_event(
                relay,
                fixed_slot.unwrap_or(payload_slot),
                payload,
                requested_at,
                response_at,
            )));
        }
        self.publish(Name::MevRelayProposerPayloadDelivered, events).await;
        Ok(Some(summary))
    }

    fn payload_event(
        &self,
        relay: &RelayClient,
        slot: u64,
        payload: ProposerPayloadDelivered,
        requested_at: SystemTime,
        response_at: SystemTime,
    ) -> DecoratedEvent {
        let t = self.timing(slot, requested_at, response_at);
        let additional = AdditionalData::MevRelayPayloadDelivered(AdditionalMevRelayPayloadDeliveredData {
            relay: Some(Self::relay_proto(relay)),
            slot: Some(t.slot),
            wallclock_slot: Some(t.wallclock_slot),
            epoch: Some(t.epoch),
            wallclock_epoch: Some(t.wallclock_epoch),
            requested_at_slot_time: Some(t.requested_at_slot_time.into()),
            response_at_slot_time: Some(t.response_at_slot_time.into()),
        });
        self.decorated_event(
            Name::MevRelayProposerPayloadDelivered,
            requested_at,
            additional,
            Data::MevRelayPayloadDelivered(payload),
        )
    }

    pub(crate) fn validator_registration_event(
        &self,
        validator: &Validator,
        relay: &RelayClient,
        registration: ValidatorRegistration,
    ) -> DecoratedEvent {
        let now = SystemTime::now();
        let w = &self.wallclock;
        let timestamp = registration
            .message
            .as_ref()
            .and_then(|m| m.timestamp)
            .map_or(0, |t| t.value);
        let registered_at = SystemTime::UNIX_EPOCH
            .checked_add(Duration::from_secs(timestamp))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        let registered_slot = w.slot_at(registered_at);
        let wallclock_slot = w.slot_at(now);
        let additional =
            AdditionalData::MevRelayValidatorRegistration(AdditionalMevRelayValidatorRegistrationData {
                relay: Some(Self::relay_proto(relay)),
                slot: Some(w.slot_v2(registered_slot, true)),
                wallclock_slot: Some(w.slot_v2(wallclock_slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(registered_slot))),
                wallclock_epoch: Some(w.epoch_v2(w.epoch_of_slot(wallclock_slot))),
                validator_index: Some(validator.index.into()),
            });
        self.decorated_event(
            Name::MevRelayValidatorRegistration,
            now,
            additional,
            Data::MevRelayValidatorRegistration(ValidatorRegistration {
                message: registration.message,
                signature: registration.signature,
            }),
        )
    }
}

struct Timing {
    slot: xatu_proto::xatu::SlotV2,
    epoch: xatu_proto::xatu::EpochV2,
    wallclock_slot: xatu_proto::xatu::SlotV2,
    wallclock_epoch: xatu_proto::xatu::EpochV2,
    requested_at_slot_time: u64,
    response_at_slot_time: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(sinks: Vec<Arc<dyn Sink>>) -> Monitor {
        Monitor::new(
            Config::default(),
            "test".into(),
            Arc::new(Wallclock::new(0, Duration::from_secs(12), 32).wrap_overflowing_slots()),
            Vec::new(),
            sinks,
            Arc::new(AtomicI64::new(0)),
        )
    }

    fn counter(name: &str, processor: &str) -> f64 {
        let prefix = format!("{name}{{processor=\"{processor}\"}} ");
        xatu_common::metrics::gather_text()
            .lines()
            .find_map(|l| l.strip_prefix(&prefix).and_then(|v| v.parse().ok()))
            .unwrap_or(0.0)
    }

    #[tokio::test]
    async fn every_event_dropped_by_a_full_queue_is_counted() {
        let outputs: Vec<xatu_common::output::Config> = serde_yaml::from_str(
            "- name: full_queue_test\n  type: http\n  config:\n    address: http://127.0.0.1:9/\n    maxQueueSize: 3\n    maxExportBatchSize: 1\n    workers: 1\n",
        )
        .unwrap();
        let sinks =
            xatu_common::output::new_sinks(&outputs, xatu_common::processor::ShippingMethod::Async).unwrap();
        let m = monitor(sinks);
        let events = (0..10).map(|_| Arc::new(DecoratedEvent::default())).collect();
        m.publish(Name::MevRelayBidTraceBuilderBlockSubmission, events)
            .await;
        assert_eq!(
            counter(
                "xatu_processor_items_dropped_total",
                "xatu_output_http_full_queue_test"
            ),
            7.0
        );
    }

    #[tokio::test]
    async fn a_delivered_payload_is_published_after_bids_for_the_same_block() {
        use axum::{Json, Router, routing::get};

        use crate::testutil::{Recorder, bid, relay, serve};

        let hash = format!("0x{}", "ab".repeat(32));
        let body = Json(serde_json::json!([bid(5, &hash)]));
        let url = serve(
            Router::new()
                .route(
                    "/relay/v1/data/bidtraces/builder_blocks_received",
                    get({
                        let body = body.clone();
                        move || async move { body }
                    }),
                )
                .route(
                    "/relay/v1/data/bidtraces/proposer_payload_delivered",
                    get(move || async move { body }),
                ),
        )
        .await;
        let relay = relay(&url);
        let recorder = Arc::new(Recorder::default());
        let m = Monitor::new(
            Config::default(),
            "test".into(),
            Arc::new(Wallclock::new(0, Duration::from_secs(12), 32)),
            vec![relay.clone()],
            vec![recorder.clone()],
            Arc::new(AtomicI64::new(0)),
        );
        let params = Params::from([("slot", "5".to_string())]);

        m.fetch_bid_traces(&relay, &params, None).await.unwrap();
        m.fetch_proposer_payload_delivered(&relay, &params, None, None)
            .await
            .unwrap();

        assert_eq!(
            recorder.names(),
            [
                Name::MevRelayBidTraceBuilderBlockSubmission,
                Name::MevRelayProposerPayloadDelivered
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn a_payload_fetched_live_is_not_published_again_by_a_forward_fill_hours_behind() {
        use axum::{Json, Router, routing::get};

        use crate::testutil::{Recorder, bid, relay, serve};

        let body = Json(serde_json::json!([bid(5, &format!("0x{}", "cd".repeat(32)))]));
        let url = serve(Router::new().route(
            "/relay/v1/data/bidtraces/proposer_payload_delivered",
            get(move || async move { body }),
        ))
        .await;
        let relay = relay(&url);
        let recorder = Arc::new(Recorder::default());
        let m = Monitor::new(
            Config::default(),
            "test".into(),
            Arc::new(Wallclock::new(0, Duration::from_secs(12), 32)),
            vec![relay.clone()],
            vec![recorder.clone()],
            Arc::new(AtomicI64::new(0)),
        );
        let live = Params::from([("slot", "5".to_string())]);
        let forward_fill = Params::from([
            ("cursor", "6".to_string()),
            ("limit", "10".to_string()),
            ("order", "desc".to_string()),
        ]);

        m.fetch_proposer_payload_delivered(&relay, &live, Some(5), None)
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_hours(3)).await;
        m.fetch_proposer_payload_delivered(&relay, &forward_fill, None, Some(4))
            .await
            .unwrap();

        assert_eq!(recorder.names(), [Name::MevRelayProposerPayloadDelivered]);
    }

    #[tokio::test(start_paused = true)]
    async fn drain_abandons_requests_still_waiting_for_a_relay() {
        let m = Arc::new(monitor(Vec::new()));
        let waiting = tokio::spawn({
            let m = m.clone();
            async move {
                let _fetching = m.inflight.begin();
                m.unless_stopped(std::future::pending::<()>()).await
            }
        });
        tokio::time::sleep(Duration::from_millis(20)).await;
        tokio::time::timeout(Duration::from_secs(1), m.inflight.drain())
            .await
            .unwrap();
        assert!(waiting.await.unwrap().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn drain_waits_for_running_fetches_and_refuses_new_ones() {
        let m = Arc::new(monitor(Vec::new()));
        let running = m.inflight.begin().unwrap();
        let drained = tokio::spawn({
            let m = m.clone();
            async move { m.inflight.drain().await }
        });
        tokio::time::timeout(Duration::from_secs(1), m.inflight.stopped())
            .await
            .unwrap();
        assert!(m.inflight.begin().is_none());
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!drained.is_finished());
        drop(running);
        tokio::time::timeout(Duration::from_secs(1), drained)
            .await
            .unwrap()
            .unwrap();
    }
}
