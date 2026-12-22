use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, anyhow};
use eth2::types::EventKind;
use futures::{FutureExt, StreamExt};
use parking_lot::Mutex;
use prometheus::CounterVec;
use tokio::sync::mpsc;
use tracing::Instrument;
use types::{PayloadAttestationMessage, SignedExecutionPayloadBidGloas, SignedProposerPreferences};
use xatu_common::output::{Sink, SinkErrorLimiter};
use xatu_proto::xatu::{DecoratedEvent, event::Name};

use super::Sentry;
use crate::{
    beacon::{NETWORK_NAME_UNKNOWN, Spec},
    cache::{DuplicateCache, Duplicates, hash_bytes},
    events::{self, Converted, Stamp, decorate},
    sse,
};

const DEFAULT_TOPICS: &[&str] = &[
    "attestation",
    "single_attestation",
    "block",
    "block_gossip",
    "chain_reorg",
    "finalized_checkpoint",
    "head",
    "voluntary_exit",
    "contribution_and_proof",
    "blob_sidecar",
];

const EVENT_QUEUE: usize = 65_536;

const OVERFLOW_REPORT_INTERVAL: Duration = Duration::from_secs(10);

pub(super) struct Dispatcher {
    sinks: Vec<Arc<dyn Sink>>,
    sink_suppress: Vec<SinkErrorLimiter>,
    cache: DuplicateCache,
    decorated: CounterVec,
    stream_reconnects: CounterVec,
    exported: AtomicU64,
    failed_reported: AtomicU64,
    stream_counts: Mutex<HashMap<String, Arc<AtomicU64>>>,
}

impl Dispatcher {
    pub(super) fn new(sinks: Vec<Arc<dyn Sink>>) -> Self {
        let sink_suppress = sinks.iter().map(|_| SinkErrorLimiter::default()).collect();
        Self {
            sinks,
            sink_suppress,
            cache: DuplicateCache::new(),
            decorated: xatu_common::metrics::counter_vec(
                "xatu_sentry_decorated_event_total",
                "Total number of decorated events received",
                &["type", "network_id"],
            ),
            stream_reconnects: xatu_common::metrics::counter_vec(
                "xatu_sentry_event_stream_reconnects_total",
                "Total number of beacon node event stream connections that ended or failed and were retried",
                &["topic", "reason"],
            ),
            exported: AtomicU64::new(0),
            failed_reported: AtomicU64::new(0),
            stream_counts: Mutex::new(HashMap::new()),
        }
    }

    /// Hands the event to every output and returns whether every one of them accepted it.
    async fn send(&self, event: DecoratedEvent) -> bool {
        let network = event
            .meta
            .as_ref()
            .and_then(|m| m.client.as_ref())
            .and_then(|c| c.ethereum.as_ref())
            .and_then(|e| e.network.as_ref())
            .map_or(0, |n| n.id);
        let network = if network == 0 {
            NETWORK_NAME_UNKNOWN.to_string()
        } else {
            network.to_string()
        };
        let event_type = event.event.as_ref().map_or(0, |e| e.name);
        let name = Name::try_from(event_type).map_or(NETWORK_NAME_UNKNOWN, |n| n.as_str_name());
        self.decorated.with_label_values(&[name, &network]).inc();
        self.exported.fetch_add(1, Ordering::Relaxed);
        let event = Arc::new(event);
        let mut accepted = true;
        for (i, sink) in self.sinks.iter().enumerate() {
            let Err(e) = sink.handle_new_decorated_event(event.clone()).await else {
                continue;
            };
            accepted = false;
            if let Some(suppressed) = self.sink_suppress[i].allow() {
                tracing::error!(
                    module = "sentry",
                    error = %e,
                    sink = sink.sink_type(),
                    event_type = event_type,
                    suppressed,
                    "Failed to send event to sink"
                );
            }
        }
        accepted
    }

    fn stream_counter(&self, topic: &str) -> Arc<AtomicU64> {
        self.stream_counts
            .lock()
            .entry(topic.to_string())
            .or_default()
            .clone()
    }

    fn count_reconnect(&self, topic: &str, reason: &str) {
        self.stream_reconnects.with_label_values(&[topic, reason]).inc();
    }

    fn record_dropped(&self, events: u64) {
        for sink in &self.sinks {
            sink.record_dropped(events);
        }
    }

    fn report_overflow(&self, topic: &str, overflow: &mut Overflow) {
        if overflow.dropped == 0 {
            return;
        }
        self.record_dropped(overflow.dropped);
        tracing::warn!(
            module = "consensus/beacon",
            topic,
            events = overflow.dropped,
            "Dropped received events because processing fell behind the event stream"
        );
        *overflow = Overflow::new();
    }

    pub(super) fn take_stream_counts(&self) -> Vec<(String, u64)> {
        let mut counts: Vec<(String, u64)> = self
            .stream_counts
            .lock()
            .iter()
            .map(|(k, v)| (k.clone(), v.swap(0, Ordering::Relaxed)))
            .filter(|(_, c)| *c > 0)
            .collect();
        counts.sort_by_key(|c| std::cmp::Reverse(c.1));
        counts
    }

    pub(super) fn take_exported(&self) -> u64 {
        self.exported.swap(0, Ordering::Relaxed)
    }

    pub(super) fn failed_since_last_summary(&self) -> u64 {
        let failed: u64 = self.sinks.iter().map(|sink| sink.failed_items()).sum();
        failed.saturating_sub(self.failed_reported.swap(failed, Ordering::Relaxed))
    }

    pub(super) async fn stop_sinks(&self) -> Vec<String> {
        let mut errs = Vec::new();
        for sink in &self.sinks {
            if let Err(e) = sink
                .stop()
                .instrument(xatu_common::log_context!(module = "sentry"))
                .await
            {
                errs.push(format!("sink {}: {e:#}", sink.name()));
            }
        }
        errs
    }
}

type Queue = mpsc::Sender<(sse::Message, Stamp)>;

pub(super) struct Overflow {
    dropped: u64,
    reported: Instant,
}

impl Overflow {
    pub(super) fn new() -> Self {
        Self {
            dropped: 0,
            reported: Instant::now(),
        }
    }
}

pub(super) enum Attempt {
    Stopped,
    Ended,
    Failed(String),
}

fn subscriber_error(e: &anyhow::Error, topic: &str) {
    if e.downcast_ref::<serde_json::Error>().is_some() {
        tracing::error!(module = "consensus/beacon", error = %e, topic, "Failed to handle event");
    } else {
        tracing::error!(module = "consensus/beacon", error = %e, topic, "Subscriber error");
    }
}

impl Sentry {
    pub(crate) async fn handle(&self, event: DecoratedEvent) -> Result<()> {
        self.beacon.synced()?;
        self.dispatcher.send(event).await;
        Ok(())
    }

    /// Like [`Sentry::handle`], but returns whether every output accepted the event, so the
    /// caller can send it again. An output only knows that once the event is exported when it
    /// ships in sync.
    pub(crate) async fn deliver(&self, event: DecoratedEvent) -> Result<bool> {
        self.beacon.synced()?;
        Ok(self.dispatcher.send(event).await)
    }

    pub(super) async fn emit(&self, c: Converted, stamp: Stamp) -> Result<()> {
        self.handle(decorate(c, stamp.at, self.client_meta(stamp.drift_ms)))
            .await
    }

    pub(crate) fn add_event_stream_events(&self, topic: &str, n: u64) {
        self.dispatcher
            .stream_counter(topic)
            .fetch_add(n, Ordering::Relaxed);
    }

    fn topics(&self) -> Vec<String> {
        self.config
            .ethereum
            .beacon_subscriptions
            .clone()
            .unwrap_or_else(|| DEFAULT_TOPICS.iter().map(|t| (*t).to_string()).collect())
    }

    pub(super) fn spawn_subscriptions(self: &Arc<Self>) {
        tracing::info!(module = "consensus/beacon", topics = ?self.topics(), "Subscribing to events upstream");
        for topic in self.topics() {
            let me = self.clone();
            let counter = self.dispatcher.stream_counter(&topic);
            match topic.as_str() {
                "attestation"
                | "single_attestation"
                | "chain_reorg"
                | "data_column_sidecar"
                | "fast_confirmation"
                | "head_v2"
                | "execution_payload_bid"
                | "proposer_preferences"
                | "payload_attestation_message" => {
                    self.lifecycle
                        .spawn_subscription(me.run_subscription(topic, false, counter));
                }
                "head"
                | "block"
                | "voluntary_exit"
                | "finalized_checkpoint"
                | "contribution_and_proof"
                | "blob_sidecar"
                | "block_gossip"
                | "execution_payload"
                | "execution_payload_gossip"
                | "execution_payload_available" => {
                    self.lifecycle
                        .spawn_subscription(me.run_subscription(topic, true, counter));
                }
                other => {
                    tracing::error!(
                        module = "consensus/beacon",
                        topic = other,
                        "unsupported event topic {other}"
                    );
                }
            }
        }
    }

    async fn run_subscription(self: Arc<Self>, topic: String, typed: bool, counter: Arc<AtomicU64>) {
        let url = self.beacon.url(&format!("/eth/v1/events?topics={topic}"));
        tracing::info!(module = "consensus/beacon", topic = %topic, "Subscribing to event");
        let (queue, received) = mpsc::channel(EVENT_QUEUE);
        let handler = tokio::spawn(
            self.clone()
                .handle_received(received, topic.clone(), typed, counter)
                .in_current_span(),
        );
        let mut overflow = Overflow::new();
        while !self.lifecycle.is_stopping() {
            let mut backoff = sse::Backoff::new(Instant::now());
            let error = loop {
                match self.stream_events(&url, &topic, &queue, &mut overflow).await {
                    Attempt::Stopped => break None,
                    Attempt::Ended => {
                        self.dispatcher.count_reconnect(&topic, "ended");
                        tracing::debug!(module = "consensus/beacon", topic = %topic, "Event stream ended, resubscribing");
                        break None;
                    }
                    Attempt::Failed(error) => {
                        self.dispatcher.count_reconnect(&topic, "failed");
                        match backoff.next(Instant::now()) {
                            Some(delay) => self.lifecycle.pause(delay).await,
                            None => break Some(error),
                        }
                    }
                }
            };
            if let Some(error) = error {
                tracing::error!(module = "consensus/beacon", error = %error, topic = %topic, "Failed to subscribe to event stream");
            }
            if self.lifecycle.is_stopping() {
                break;
            }
            self.lifecycle.pause(Duration::from_secs(1)).await;
        }
        self.dispatcher.report_overflow(&topic, &mut overflow);
        drop(queue);
        let _ = handler.await;
    }

    pub(super) async fn stream_events(
        self: &Arc<Self>,
        url: &str,
        topic: &str,
        queue: &Queue,
        overflow: &mut Overflow,
    ) -> Attempt {
        if self.lifecycle.is_stopping() {
            return Attempt::Stopped;
        }
        let request = self
            .beacon
            .http
            .get(url)
            .header("Accept", "text/event-stream")
            .send();
        let rsp = tokio::select! {
            () = self.lifecycle.stopped() => return Attempt::Stopped,
            rsp = request => rsp.and_then(reqwest::Response::error_for_status),
        };
        let rsp = match rsp {
            Ok(rsp) => rsp,
            Err(e) => return Attempt::Failed(e.without_url().to_string()),
        };
        let mut stream = rsp.bytes_stream().fuse();
        let mut decoder = sse::Decoder::default();
        loop {
            match self.lifecycle.next_until_stopping(&mut stream).await {
                Some(Ok(chunk)) => {
                    decoder.push(&chunk);
                    self.enqueue(&mut decoder, topic, queue, overflow);
                    if decoder.overflowed() {
                        return Attempt::Failed(format!(
                            "event stream message is larger than {} bytes",
                            sse::MAX_MESSAGE
                        ));
                    }
                }
                Some(Err(e)) => return Attempt::Failed(e.to_string()),
                None if self.lifecycle.is_stopping() => {
                    while !self.lifecycle.drain_expired()
                        && let Some(Some(Ok(chunk))) = stream.next().now_or_never()
                    {
                        decoder.push(&chunk);
                        self.enqueue(&mut decoder, topic, queue, overflow);
                    }
                    return Attempt::Stopped;
                }
                None => return Attempt::Ended,
            }
        }
    }

    fn enqueue(&self, decoder: &mut sse::Decoder, topic: &str, queue: &Queue, overflow: &mut Overflow) {
        while let Some(m) = decoder.next_message() {
            if queue.try_send((m, self.stamp())).is_err() {
                overflow.dropped += 1;
            }
        }
        if overflow.dropped > 0 && overflow.reported.elapsed() >= OVERFLOW_REPORT_INTERVAL {
            self.dispatcher.report_overflow(topic, overflow);
        }
    }

    async fn handle_received(
        self: Arc<Self>,
        mut received: mpsc::Receiver<(sse::Message, Stamp)>,
        topic: String,
        typed: bool,
        counter: Arc<AtomicU64>,
    ) {
        let mut dropped = 0;
        while let Some((m, stamp)) = received.recv().await {
            if self.lifecycle.drain_expired() {
                dropped += 1;
                continue;
            }
            let handled = if typed {
                match EventKind::<Spec>::from_sse_bytes(&m.event, &m.data) {
                    Ok(ev) => {
                        counter.fetch_add(1, Ordering::Relaxed);
                        self.on_typed(ev, stamp).await
                    }
                    Err(e) => {
                        tracing::error!(module = "consensus/beacon", error = ?e, topic, "Failed to handle event");
                        continue;
                    }
                }
            } else {
                counter.fetch_add(1, Ordering::Relaxed);
                self.on_raw(&m.event, &m.data, stamp).await
            };
            if let Err(e) = handled {
                subscriber_error(&e, &topic);
            }
        }
        if dropped > 0 {
            self.dispatcher.record_dropped(dropped);
            tracing::warn!(
                module = "consensus/beacon",
                topic,
                events = dropped,
                "Dropped received events that were not processed before the shutdown deadline"
            );
        }
    }

    fn dedupe_typed<T: serde::Serialize>(cache: &Duplicates, ev: &T) -> Result<bool> {
        Ok(cache.seen(hash_bytes(&serde_json::to_vec(ev)?)))
    }

    async fn on_typed(self: &Arc<Self>, ev: EventKind<Spec>, stamp: Stamp) -> Result<()> {
        let now = stamp.at;
        self.beacon.synced()?;
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("missing wallclock"))?
            .clone();
        let c = &self.dispatcher.cache;
        let converted = match &ev {
            EventKind::Head(h) => {
                if Self::dedupe_typed(&c.head, h)? {
                    return Ok(());
                }
                self.emit(events::head(&w, now, h), stamp).await?;
                if let Err(e) = self.execution.on_head_event().await {
                    tracing::debug!(module = "sentry", error = %e, "Failed to trigger state size polling on head event");
                }
                return Ok(());
            }
            EventKind::Block(b) => {
                if Self::dedupe_typed(&c.block, b)? {
                    return Ok(());
                }
                if self.config.beacon_blob.enabled {
                    let me = self.clone();
                    let (root, slot) = (b.block, b.slot.as_u64());
                    self.spawn_task(async move {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        me.fetch_and_emit_beacon_blobs(root, slot).await;
                    });
                }
                let converted = events::block(&w, now, b);
                self.emit(converted, stamp).await?;
                let me = self.clone();
                let root = b.block;
                self.spawn_task(async move {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    me.fetch_and_emit_block(root, stamp).await;
                });
                return Ok(());
            }
            EventKind::VoluntaryExit(e) => {
                if Self::dedupe_typed(&c.voluntary_exit, e)? {
                    return Ok(());
                }
                events::voluntary_exit(&w, e)
            }
            EventKind::FinalizedCheckpoint(f) => {
                if Self::dedupe_typed(&c.finalized_checkpoint, f)? {
                    return Ok(());
                }
                events::finalized_checkpoint(&w, f)
            }
            EventKind::ContributionAndProof(cp) => {
                if Self::dedupe_typed(&c.contribution_and_proof, cp)? {
                    return Ok(());
                }
                events::contribution_and_proof(&w, now, cp)
            }
            EventKind::BlobSidecar(b) => {
                if Self::dedupe_typed(&c.blob_sidecar, b)? {
                    return Ok(());
                }
                events::blob_sidecar(&w, now, b)
            }
            EventKind::BlockGossip(b) => {
                if Self::dedupe_typed(&c.block_gossip, b)? {
                    return Ok(());
                }
                events::block_gossip(&w, now, b)
            }
            EventKind::ExecutionPayload(e) => {
                if Self::dedupe_typed(&c.execution_payload, e)? {
                    return Ok(());
                }
                self.execution.on_execution_block(e.block_hash.into_root());
                events::execution_payload(&w, now, e)
            }
            EventKind::ExecutionPayloadGossip(e) => {
                if Self::dedupe_typed(&c.execution_payload_gossip, e)? {
                    return Ok(());
                }
                events::execution_payload_gossip(&w, now, e)
            }
            EventKind::ExecutionPayloadAvailable(e) => {
                if Self::dedupe_typed(&c.execution_payload_available, e)? {
                    return Ok(());
                }
                events::execution_payload_available(&w, now, e)
            }
            other => return Err(anyhow!("unknown event topic {}", other.topic_name())),
        };
        self.emit(converted, stamp).await
    }

    async fn on_raw(self: &Arc<Self>, topic: &str, data: &str, stamp: Stamp) -> Result<()> {
        let now = stamp.at;
        self.beacon.synced()?;
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("missing wallclock"))?
            .clone();
        let c = &self.dispatcher.cache;
        let converted = match topic {
            "attestation" | "single_attestation" => {
                let a: events::RawAttestation = serde_json::from_str(data)?;
                if c.attestation.seen(a.dedup_key()) {
                    return Ok(());
                }
                if topic == "single_attestation" && !a.is_single() {
                    return Err(anyhow!("invalid single attestation"));
                }
                if a.is_single() {
                    events::single_attestation(&w, now, &a)?
                } else {
                    events::attestation(&self.beacon, &w, now, &a)?
                }
            }
            "chain_reorg" => {
                let r: events::ChainReorg = serde_json::from_str(data)?;
                if c.chain_reorg.seen_bytes(data.as_bytes()) {
                    return Ok(());
                }
                self.emit(events::chain_reorg(&w, now, &r), stamp).await?;
                let me = self.clone();
                self.spawn_task(async move { me.beacon.on_chain_reorg().await });
                if self.config.fork_choice.enabled && self.config.fork_choice.on_re_org_event.enabled {
                    let me = self.clone();
                    self.spawn_task(async move {
                        if let Err(e) = me.on_reorg_fork_choice(&r, stamp).await {
                            tracing::error!(module = "sentry", error = %e, "Failed to fetch fork choice after re-org event");
                        }
                    });
                }
                return Ok(());
            }
            "data_column_sidecar" => {
                let d: events::DataColumnSidecar = serde_json::from_str(data)?;
                if c.data_column_sidecar.seen_bytes(data.as_bytes()) {
                    return Ok(());
                }
                events::data_column_sidecar(&w, now, &d)
            }
            "fast_confirmation" => {
                let f: events::FastConfirmation = serde_json::from_str(data)?;
                if c.fast_confirmation.seen(f.dedup_key()) {
                    return Ok(());
                }
                events::fast_confirmation(&w, now, &f)
            }
            "head_v2" => {
                let h = events::HeadV2::parse(data)?;
                if c.head_v3.seen_bytes(data.as_bytes()) {
                    return Ok(());
                }
                self.emit(events::head_v2(&w, now, &h), stamp).await?;
                if let Err(e) = self.execution.on_head_event().await {
                    tracing::debug!(module = "sentry", error = %e, "Failed to trigger state size polling on head_v2 event");
                }
                return Ok(());
            }
            "execution_payload_bid" => {
                let b: SignedExecutionPayloadBidGloas<Spec> = events::versioned(data)?;
                if c.execution_payload_bid.seen_bytes(data.as_bytes()) {
                    return Ok(());
                }
                events::execution_payload_bid(&w, now, &b)
            }
            "payload_attestation_message" => {
                let m: PayloadAttestationMessage = events::versioned(data)?;
                if c.payload_attestation.seen_bytes(data.as_bytes()) {
                    return Ok(());
                }
                events::payload_attestation(&w, now, &m)
            }
            "proposer_preferences" => {
                let p: SignedProposerPreferences = events::versioned(data)?;
                if c.proposer_preferences.seen_bytes(data.as_bytes()) {
                    return Ok(());
                }
                events::proposer_preferences(&w, now, &p)
            }
            other => return Err(anyhow!("unknown event topic {other}")),
        };
        self.emit(converted, stamp).await
    }
}
