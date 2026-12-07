use std::{
    collections::HashMap,
    future::Future,
    hash::{Hash, Hasher},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicI64, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Result, anyhow};
use eth2::types::{BlockId, EventKind};
use futures::{FutureExt, Stream, StreamExt};
use prometheus::{CounterVec, GaugeVec};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::Instrument;
use types::{
    Hash256, PayloadAttestationMessage, SignedBeaconBlock, SignedExecutionPayloadBidGloas,
    SignedProposerPreferences,
};
use xatu_common::output::{Admission, Sink};
use xatu_proto::{
    pbjson_types::{Int64Value, UInt64Value},
    xatu::{
        ClientMeta, DecoratedEvent, ModuleName,
        client_meta::{
            self, AdditionalData, AdditionalEthV1BeaconBlobData, AdditionalEthV1BeaconCommitteeData,
            AdditionalEthV1ProposerDutyData, AdditionalEthV2BeaconBlockV2Data,
        },
        decorated_event::Data,
        eth::v1 as ev1,
        event::Name,
    },
};

use crate::{
    beacon::{BeaconNode, DutyUpdate, EpochCommittees, Spec},
    block,
    cache::{DuplicateCache, hash_bytes},
    config::Config,
    events::{self, Converted, Stamp, decorate, root},
    forkchoice::ForkChoice,
    hexfmt::prefixed,
    networks::NETWORK_NAME_UNKNOWN,
    otlp, sse,
};
use xatu_common::duration;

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

struct Metrics {
    decorated: CounterVec,
    stream_reconnects: CounterVec,
    execution_watcher_up: GaugeVec,
}

pub(crate) struct Sentry {
    pub(crate) config: Config,
    preset_name: String,
    id: String,
    pub(crate) beacon: Arc<BeaconNode>,
    sinks: Vec<Arc<dyn Sink>>,
    sink_suppress: Vec<Mutex<(Option<Instant>, u64)>>,
    pub(crate) cache: DuplicateCache,
    clock_drift_ms: AtomicI64,
    metrics: Metrics,
    base_meta: RwLock<Arc<ClientMeta>>,
    exported: AtomicU64,
    failed_reported: AtomicU64,
    stream_counts: Mutex<HashMap<String, Arc<AtomicU64>>>,
    producers: Mutex<Vec<tokio::task::AbortHandle>>,
    subscriptions: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    stopping: CancellationToken,
    drain_deadline: OnceLock<Instant>,
    pub(crate) fork_choice: ForkChoice,
    pub(crate) execution: crate::execution::Execution,
    otlp: Mutex<Option<Arc<otlp::Receiver>>>,
}

impl Sentry {
    pub(crate) fn new(
        config: Config,
        preset_name: String,
        beacon: Arc<BeaconNode>,
        sinks: Vec<Arc<dyn Sink>>,
    ) -> Arc<Self> {
        let sink_suppress = sinks.iter().map(|_| Mutex::new((None, 0))).collect();
        Arc::new(Self {
            config,
            preset_name,
            id: uuid::Uuid::new_v4().to_string(),
            beacon,
            sinks,
            sink_suppress,
            cache: DuplicateCache::new(),
            clock_drift_ms: AtomicI64::new(0),
            metrics: Metrics {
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
                execution_watcher_up: xatu_common::metrics::gauge_vec(
                    "xatu_sentry_execution_watcher_up",
                    "Whether an enabled execution watcher is running (1) or still retrying its start (0)",
                    &["watcher"],
                ),
            },
            base_meta: RwLock::new(Arc::new(ClientMeta::default())),
            exported: AtomicU64::new(0),
            failed_reported: AtomicU64::new(0),
            stream_counts: Mutex::new(HashMap::new()),
            producers: Mutex::new(Vec::new()),
            subscriptions: Mutex::new(Vec::new()),
            stopping: CancellationToken::new(),
            drain_deadline: OnceLock::new(),
            fork_choice: ForkChoice::new(),
            execution: crate::execution::Execution::default(),
            otlp: Mutex::new(None),
        })
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn stamp(&self) -> Stamp {
        Stamp::corrected(SystemTime::now(), self.clock_drift_ms.load(Ordering::Relaxed))
    }

    pub(crate) fn drift_ms(&self) -> i64 {
        self.clock_drift_ms.load(Ordering::Relaxed)
    }

    fn refresh_meta(&self) -> Result<()> {
        let network = self.beacon.network();
        let name = if self.config.name.is_empty() {
            self.beacon.node_id_hash()?
        } else {
            self.config.name.clone()
        };
        let mut network_name = network.name;
        if !self.config.ethereum.override_network_name.is_empty() {
            network_name.clone_from(&self.config.ethereum.override_network_name);
        }
        let node_version = self.beacon.node_version();
        let meta = ClientMeta {
            name,
            version: xatu_common::version::short(),
            id: self.id.clone(),
            implementation: xatu_common::version::IMPLEMENTATION.to_string(),
            module_name: ModuleName::Sentry as i32,
            os: xatu_common::version::os().to_string(),
            clock_drift: 0,
            clock_drift_ms: None,
            ethereum: Some(client_meta::Ethereum {
                network: Some(client_meta::ethereum::Network {
                    name: network_name,
                    id: network.id,
                }),
                execution: Some(client_meta::ethereum::Execution::default()),
                consensus: Some(client_meta::ethereum::Consensus {
                    implementation: client_from_string(&node_version),
                    version: node_version,
                }),
            }),
            labels: self.config.labels.clone(),
            preset_name: self.preset_name.clone(),
            additional_data: None,
        };
        *self
            .base_meta
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(meta);
        Ok(())
    }

    /// The client meta for an event whose timestamps were shifted by
    /// `drift_ms`, the NTP correction read once for that event.
    pub(crate) fn client_meta(&self, drift_ms: i64) -> ClientMeta {
        let base = self
            .base_meta
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if base.id.is_empty()
            && let Err(e) = self.refresh_meta()
        {
            tracing::error!(module = "sentry", error = %e, "Failed to create client meta");
        }
        let mut meta = (**self
            .base_meta
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
        .clone();
        meta.clock_drift = drift_ms as u64;
        meta.clock_drift_ms = Some(Int64Value { value: drift_ms });
        meta
    }

    pub(crate) async fn handle(&self, event: DecoratedEvent) -> Result<()> {
        self.beacon.synced()?;
        let event_type =
            self.record_decorated_event(&event, event.meta.as_ref().and_then(|m| m.client.as_ref()));
        let event = Arc::new(event);
        for (i, sink) in self.sinks.iter().enumerate() {
            if let Err(e) = sink.handle_new_decorated_event(event.clone()).await {
                self.log_sink_error(i, event_type, &e);
            }
        }
        Ok(())
    }

    /// Counts `event`, whose client meta is `client`, in the decorated event
    /// metric and the summary, returning its event type.
    fn record_decorated_event(&self, event: &DecoratedEvent, client: Option<&ClientMeta>) -> i32 {
        let network = client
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
        self.metrics.decorated.with_label_values(&[name, &network]).inc();
        self.exported.fetch_add(1, Ordering::Relaxed);
        event_type
    }

    fn log_sink_error(&self, i: usize, event_type: i32, e: &anyhow::Error) {
        let mut s = self.sink_suppress[i]
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if s.0.is_some_and(|t| t.elapsed() < Duration::from_secs(10)) {
            s.1 += 1;
            return;
        }
        tracing::error!(
            module = "sentry",
            error = %e,
            sink = self.sinks[i].sink_type(),
            event_type = event_type,
            suppressed = s.1,
            "Failed to send event to sink"
        );
        *s = (Some(Instant::now()), 0);
    }

    /// The client meta of an OTLP event, once the beacon node metadata is
    /// ready. Its timestamps come from the sender, so no clock drift applies.
    pub(crate) fn otlp_client_meta(&self) -> Result<ClientMeta> {
        self.beacon.metadata_ready()?;
        if self.config.name.is_empty() {
            self.beacon.node_id_hash()?;
        }
        let mut meta = self.client_meta(0);
        meta.clock_drift = 0;
        Ok(meta)
    }

    /// Hands an OTLP event to every sink, skipping the synced check, and
    /// combines what the sinks report into the event's admission.
    pub(crate) async fn admit_otlp_event(
        &self,
        event: DecoratedEvent,
        client: Arc<ClientMeta>,
        cancel: CancellationToken,
    ) -> otlp::Admission {
        let event_type = self.record_decorated_event(&event, Some(&client));
        let event = Arc::new(event);
        let (mut admitted, mut unknown, mut rejected, mut retryable) = (false, false, false, false);
        for (i, sink) in self.sinks.iter().enumerate() {
            if cancel.is_cancelled() {
                (rejected, retryable) = (true, true);
                break;
            }
            let (admission, result) = sink.admit_shared_meta_event(event.clone(), client.clone()).await;
            let transient = result
                .as_ref()
                .err()
                .is_some_and(xatu_common::output::is_transient_write_error);
            if let Err(e) = &result {
                self.log_sink_error(i, event_type, e);
            }
            match admission {
                Admission::Admitted => admitted = true,
                Admission::Filtered => {}
                Admission::Rejected => {
                    rejected = true;
                    retryable = retryable || transient;
                }
                Admission::Unknown => unknown = true,
            }
        }
        if rejected && (admitted || unknown) {
            otlp::Admission::Incomplete
        } else if retryable {
            otlp::Admission::Unavailable
        } else if rejected {
            otlp::Admission::Rejected
        } else if unknown || self.sinks.is_empty() {
            otlp::Admission::Unknown
        } else if admitted {
            otlp::Admission::Admitted
        } else {
            otlp::Admission::Filtered
        }
    }

    /// Starts the OTLP receiver when `otlp.enabled` is set.
    pub(crate) async fn start_otlp_receiver(self: &Arc<Self>) -> Result<()> {
        let Some(config) = self.config.otlp.clone().filter(|c| c.enabled) else {
            return Ok(());
        };
        let meta = Arc::downgrade(self);
        let emit = Arc::downgrade(self);
        let receiver = otlp::Receiver::new(
            config,
            Arc::new(move || {
                meta.upgrade()
                    .ok_or_else(|| anyhow!("sentry is stopped"))?
                    .otlp_client_meta()
            }),
            Arc::new(move |event, client, cancel| {
                let sentry = emit.upgrade();
                Box::pin(async move {
                    match sentry {
                        Some(s) => s.admit_otlp_event(event, client, cancel).await,
                        None => otlp::Admission::Unavailable,
                    }
                })
            }),
        )?;
        receiver.start().await?;
        *self
            .otlp
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Arc::new(receiver));
        Ok(())
    }

    async fn emit(&self, c: Converted, stamp: Stamp) -> Result<()> {
        self.handle(decorate(c, stamp.at, self.client_meta(stamp.drift_ms)))
            .await
    }

    pub(crate) fn add_event_stream_events(&self, topic: &str, n: u64) {
        self.stream_counter(topic).fetch_add(n, Ordering::Relaxed);
    }

    pub(crate) fn set_execution_watcher_up(&self, watcher: &str, up: bool) {
        self.metrics
            .execution_watcher_up
            .with_label_values(&[watcher])
            .set(if up { 1.0 } else { 0.0 });
    }

    fn stream_counter(&self, topic: &str) -> Arc<AtomicU64> {
        self.stream_counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(topic.to_string())
            .or_default()
            .clone()
    }

    pub(crate) fn topics(&self) -> Vec<String> {
        self.config
            .ethereum
            .beacon_subscriptions
            .clone()
            .unwrap_or_else(|| DEFAULT_TOPICS.iter().map(|t| (*t).to_string()).collect())
    }

    pub(crate) fn spawn_subscriptions(self: &Arc<Self>) {
        tracing::info!(module = "consensus/beacon", topics = ?self.topics(), "Subscribing to events upstream");
        for topic in self.topics() {
            let me = self.clone();
            let counter = self.stream_counter(&topic);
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
                    self.spawn_subscription(me.run_subscription(topic, false, counter));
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
                    self.spawn_subscription(me.run_subscription(topic, true, counter));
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
        while !self.stopping.is_cancelled() {
            let mut backoff = sse::Backoff::new(Instant::now());
            let error = loop {
                match self.stream_events(&url, &topic, &queue, &mut overflow).await {
                    Attempt::Stopped => break None,
                    Attempt::Ended => {
                        self.count_reconnect(&topic, "ended");
                        tracing::debug!(module = "consensus/beacon", topic = %topic, "Event stream ended, resubscribing");
                        break None;
                    }
                    Attempt::Failed(error) => {
                        self.count_reconnect(&topic, "failed");
                        match backoff.next(Instant::now()) {
                            Some(delay) => self.pause(delay).await,
                            None => break Some(error),
                        }
                    }
                }
            };
            if let Some(error) = error {
                tracing::error!(module = "consensus/beacon", error = %error, topic = %topic, "Failed to subscribe to event stream");
            }
            if self.stopping.is_cancelled() {
                break;
            }
            self.pause(Duration::from_secs(1)).await;
        }
        self.report_overflow(&topic, &mut overflow);
        drop(queue);
        let _ = handler.await;
    }

    fn count_reconnect(&self, topic: &str, reason: &str) {
        self.metrics
            .stream_reconnects
            .with_label_values(&[topic, reason])
            .inc();
    }

    async fn stream_events(
        self: &Arc<Self>,
        url: &str,
        topic: &str,
        queue: &Queue,
        overflow: &mut Overflow,
    ) -> Attempt {
        if self.stopping.is_cancelled() {
            return Attempt::Stopped;
        }
        let request = self
            .beacon
            .http
            .get(url)
            .header("Accept", "text/event-stream")
            .send();
        let rsp = tokio::select! {
            () = self.stopping.cancelled() => return Attempt::Stopped,
            rsp = request => rsp.and_then(reqwest::Response::error_for_status),
        };
        let rsp = match rsp {
            Ok(rsp) => rsp,
            Err(e) => return Attempt::Failed(e.without_url().to_string()),
        };
        let mut stream = rsp.bytes_stream().fuse();
        let mut decoder = sse::Decoder::default();
        loop {
            match self.next_until_stopping(&mut stream).await {
                Some(Ok(chunk)) => {
                    decoder.push(&chunk);
                    self.enqueue(&mut decoder, topic, queue, overflow);
                }
                Some(Err(e)) => return Attempt::Failed(e.to_string()),
                None if self.stopping.is_cancelled() => {
                    while !self.drain_expired()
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
            self.report_overflow(topic, overflow);
        }
    }

    fn report_overflow(&self, topic: &str, overflow: &mut Overflow) {
        if overflow.dropped == 0 {
            return;
        }
        for sink in &self.sinks {
            sink.record_dropped(overflow.dropped);
        }
        tracing::warn!(
            module = "consensus/beacon",
            topic,
            events = overflow.dropped,
            "Dropped received events because processing fell behind the event stream"
        );
        *overflow = Overflow::new();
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
            if self.drain_expired() {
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
            for sink in &self.sinks {
                sink.record_dropped(dropped);
            }
            tracing::warn!(
                module = "consensus/beacon",
                topic,
                events = dropped,
                "Dropped received events that were not processed before the shutdown deadline"
            );
        }
    }

    async fn next_until_stopping<S: Stream + Unpin>(&self, stream: &mut S) -> Option<S::Item> {
        tokio::select! {
            biased;
            () = self.stopping.cancelled() => None,
            item = stream.next() => item,
        }
    }

    fn drain_expired(&self) -> bool {
        self.drain_deadline
            .get()
            .is_some_and(|deadline| Instant::now() >= *deadline)
    }

    async fn pause(&self, delay: Duration) {
        tokio::select! {
            () = self.stopping.cancelled() => {}
            () = tokio::time::sleep(delay) => {}
        }
    }

    fn dedupe_typed<T: serde::Serialize>(cache: &crate::cache::Duplicates, ev: &T) -> Result<bool> {
        Ok(cache.seen(hash_bytes(&serde_json::to_vec(ev)?)))
    }

    async fn on_typed(self: &Arc<Self>, ev: EventKind<Spec>, stamp: Stamp) -> Result<()> {
        let now = stamp.at;
        if let EventKind::Block(b) = &ev
            && self.config.beacon_blob_enabled()
        {
            let me = self.clone();
            let (root, slot) = (b.block, b.slot.as_u64());
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                me.fetch_and_emit_beacon_blobs(root, slot).await;
            });
        }
        self.beacon.synced()?;
        let w = self
            .beacon
            .wallclock()
            .ok_or_else(|| anyhow!("missing wallclock"))?
            .clone();
        let c = &self.cache;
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
                let converted = events::block(&w, now, b);
                self.emit(converted, stamp).await?;
                let me = self.clone();
                let root = b.block;
                tokio::spawn(async move {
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
        let c = &self.cache;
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
                tokio::spawn(async move { me.beacon.on_chain_reorg().await });
                if self.config.fork_choice().enabled && self.config.fork_choice().on_re_org_event.enabled {
                    let me = self.clone();
                    tokio::spawn(async move {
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

    async fn fetch_and_emit_block(&self, block_root: Hash256, stamp: Stamp) {
        let mut attempts = 0;
        let rsp = loop {
            match self
                .beacon
                .client
                .get_beacon_blocks::<Spec>(BlockId::Root(block_root))
                .await
            {
                Ok(Some(r)) => break r,
                Ok(None) => return,
                Err(e) => {
                    tracing::error!(module = "sentry", error = %e, "Failed to fetch block");
                    attempts += 1;
                    if attempts == BLOCK_FETCH_ATTEMPTS {
                        return;
                    }
                    tokio::time::sleep(Duration::from_secs(1)).await;
                }
            }
        };
        let signed = rsp.data();
        let data = match block::convert(signed) {
            Ok(d) => d,
            Err(e) => {
                tracing::error!(module = "sentry", error = %e, "Failed to decorate event");
                return;
            }
        };
        if let Err(e) = self.beacon.synced() {
            tracing::error!(module = "sentry", error = %e, event = "BEACON_API_ETH_V2_BEACON_BLOCK_V2", "Failed to check if event should be ignored");
            return;
        }
        if self.cache.beacon_block.seen(hash_bytes(&data.message_ssz)) {
            return;
        }
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        if data.slot < w.current_slot().wrapping_sub(16) {
            return;
        }
        if matches!(data.version, "phase0" | "altair") {
            tracing::warn!(
                module = "sentry",
                event = "BEACON_API_ETH_V2_BEACON_BLOCK_V2",
                error = format!("{} block does not have execution transactions", data.version),
                "Failed to get execution transactions"
            );
        }
        let mut tx_bytes = Vec::new();
        let mut tx_size = 0u64;
        for t in &data.transactions {
            tx_size += t.len() as u64;
            tx_bytes.extend_from_slice(t);
        }
        let compressed = |b: &[u8]| {
            snap::raw::Encoder::new()
                .compress_vec(b)
                .map_or(0, |c| c.len() as u64)
        };
        let extra = AdditionalEthV2BeaconBlockV2Data {
            slot: Some(w.slot_v2(data.slot, true)),
            epoch: Some(w.epoch_v2(w.epoch_of_slot(data.slot))),
            version: data.version.to_string(),
            block_root: root(&block_root),
            finalized_when_requested: false,
            total_bytes: Some(UInt64Value {
                value: data.message_ssz.len() as u64,
            }),
            total_bytes_compressed: Some(UInt64Value {
                value: compressed(&data.message_ssz),
            }),
            transactions_count: Some(UInt64Value {
                value: data.transactions.len() as u64,
            }),
            transactions_total_bytes: Some(UInt64Value { value: tx_size }),
            transactions_total_bytes_compressed: Some(UInt64Value {
                value: compressed(&tx_bytes),
            }),
            payload_present: None,
        };
        let c = Converted {
            name: Name::BeaconApiEthV2BeaconBlockV2,
            data: Data::EthV2BeaconBlockV2(data.event),
            extra: Some(AdditionalData::EthV2BeaconBlockV2(extra)),
        };
        if let Err(e) = self.emit(c, stamp).await {
            tracing::error!(module = "sentry", error = %e, "Failed to handle new decorated event");
        }
    }

    async fn fetch_and_emit_beacon_blobs(&self, block_root: Hash256, slot: u64) {
        let rsp = match self
            .beacon
            .client
            .get_beacon_blocks::<Spec>(BlockId::Root(block_root))
            .await
        {
            Ok(Some(r)) => r,
            Ok(None) => {
                tracing::debug!(module = "sentry", block_root = %root(&block_root), slot, "Block not found for beacon blob extraction");
                return;
            }
            Err(e) => {
                tracing::error!(module = "sentry", error = %e, block_root = %root(&block_root), slot, "Failed to fetch block for beacon blob extraction");
                return;
            }
        };
        let signed = rsp.data();
        let commitments: &[types::KzgCommitment] = if let SignedBeaconBlock::Gloas(b) = signed {
            &b.message
                .body
                .signed_execution_payload_bid
                .message
                .blob_kzg_commitments
        } else if let SignedBeaconBlock::Pq(b) = signed {
            &b.message
                .body
                .signed_execution_payload_bid
                .message
                .blob_kzg_commitments
        } else if let Ok(c) = signed.message().body().blob_kzg_commitments() {
            c
        } else {
            tracing::debug!(
                module = "sentry",
                slot,
                "Block version does not support KZG commitments"
            );
            return;
        };
        if commitments.is_empty() {
            return;
        }
        let proposer = signed.message().proposer_index();
        let parent = signed.message().parent_root();
        let stamp = self.stamp();
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        for (i, commitment) in commitments.iter().enumerate() {
            let versioned = commitment.calculate_versioned_hash();
            let blob = ev1::Blob {
                slot: Some(UInt64Value { value: slot }),
                index: Some(UInt64Value { value: i as u64 }),
                block_root: root(&block_root),
                block_parent_root: root(&parent),
                proposer_index: Some(UInt64Value { value: proposer }),
                kzg_commitment: prefixed(&commitment.0),
                versioned_hash: root(&versioned),
            };
            if self.beacon.synced().is_err() {
                continue;
            }
            let key = format!("{slot}-{i}-{}-{}", root(&block_root), blob.kzg_commitment);
            if self.cache.beacon_blob.seen_bytes(key.as_bytes()) {
                continue;
            }
            let c = Converted {
                name: Name::BeaconApiEthV1BeaconBlob,
                data: Data::EthV1BeaconBlob(blob),
                extra: Some(AdditionalData::EthV1BeaconBlob(AdditionalEthV1BeaconBlobData {
                    slot: Some(w.slot_v2(slot, true)),
                    epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                })),
            };
            if let Err(e) = self.emit(c, stamp).await {
                tracing::error!(module = "sentry", error = %e, slot, index = i, "Failed to handle beacon blob event");
            }
        }
    }

    async fn emit_committees(&self, epoch: u64, committees: &EpochCommittees) {
        let stamp = Stamp::uncorrected(SystemTime::now());
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        for committee in &committees.list {
            let slot = committee.slot.as_u64();
            let mut hasher = std::hash::DefaultHasher::new();
            (epoch, slot, committee.index, &committee.validators).hash(&mut hasher);
            let key = hasher.finish();
            if self.cache.beacon_committee.seen(key) {
                continue;
            }
            let c = Converted {
                name: Name::BeaconApiEthV1BeaconCommittee,
                data: Data::EthV1BeaconCommittee(ev1::Committee {
                    slot: Some(UInt64Value { value: slot }),
                    index: Some(UInt64Value {
                        value: committee.index,
                    }),
                    validators: committee
                        .validators
                        .iter()
                        .map(|v| UInt64Value { value: *v })
                        .collect(),
                }),
                extra: Some(AdditionalData::EthV1BeaconCommittee(
                    AdditionalEthV1BeaconCommitteeData {
                        slot: Some(w.slot_v2(slot, true)),
                        epoch: Some(w.epoch_v2(epoch)),
                        state_id: String::new(),
                    },
                )),
            };
            if let Err(e) = self.emit(c, stamp).await {
                self.cache.beacon_committee.forget(key);
                tracing::error!(module = "sentry", error = %e, "Failed to handle decorated beacon committee event");
            }
        }
    }

    async fn emit_proposer_duties(&self, duties: &[eth2::types::ProposerData]) {
        let stamp = Stamp::uncorrected(SystemTime::now());
        let Some(w) = self.beacon.wallclock() else {
            return;
        };
        for duty in duties {
            let slot = duty.slot.as_u64();
            let c = Converted {
                name: Name::BeaconApiEthV1ProposerDuty,
                data: Data::EthV1ProposerDuty(ev1::ProposerDuty {
                    slot: Some(UInt64Value { value: slot }),
                    pubkey: crate::beacon::duty_pubkey(&duty.pubkey),
                    validator_index: Some(UInt64Value {
                        value: duty.validator_index,
                    }),
                }),
                extra: Some(AdditionalData::EthV1ProposerDuty(
                    AdditionalEthV1ProposerDutyData {
                        slot: Some(w.slot_v2(slot, true)),
                        epoch: Some(w.epoch_v2(w.epoch_of_slot(slot))),
                        state_id: "head".to_string(),
                    },
                )),
            };
            if let Err(e) = self.emit(c, stamp).await {
                tracing::error!(module = "sentry", error = %e, "Failed to handle decorated beacon committee event");
            }
        }
    }

    pub(crate) fn spawn_duty_watcher(
        self: &Arc<Self>,
        mut rx: mpsc::UnboundedReceiver<DutyUpdate>,
        is_ready: Arc<std::sync::atomic::AtomicBool>,
    ) {
        let me = self.clone();
        self.spawn_producer(async move {
            while let Some(update) = rx.recv().await {
                match update {
                    DutyUpdate::Proposers(duties) => {
                        if me.config.proposer_duty_enabled() {
                            me.emit_proposer_duties(&duties).await;
                        }
                    }
                    DutyUpdate::Committees(epoch, committees) => {
                        if !me.config.beacon_committees_enabled() || !is_ready.load(Ordering::Relaxed) {
                            continue;
                        }
                        let current = me.beacon.wallclock().map_or(0, |w| w.current_epoch());
                        if epoch != current && epoch != current + 1 {
                            continue;
                        }
                        me.emit_committees(epoch, &committees).await;
                    }
                }
            }
        });
    }

    pub(crate) async fn on_ready(self: &Arc<Self>) -> Result<()> {
        tracing::info!(
            module = "sentry",
            "Internal beacon node is ready, subscribing to events"
        );
        if self.beacon.network().name == NETWORK_NAME_UNKNOWN {
            return Err(anyhow!(
                "Unable to determine Ethereum network. Provide an override network name via ethereum.overrideNetworkName"
            ));
        }
        self.refresh_meta()?;
        let me = self.clone();
        self.spawn_producer(async move {
            let mut t = tokio::time::interval(Duration::from_secs(1));
            loop {
                t.tick().await;
                if let Err(e) = me.refresh_meta() {
                    tracing::debug!(module = "sentry", error = %e, "Failed to refresh client meta");
                }
            }
        });
        let epoch = self.beacon.wallclock().map_or(0, |w| w.current_epoch());
        if self.config.beacon_committees_enabled() {
            match self.beacon.attestation_duties(epoch) {
                Ok(c) => self.emit_committees(epoch, &c).await,
                Err(e) => {
                    tracing::error!(module = "sentry", error = %e, "Failed to obtain beacon committees");
                }
            }
        }
        if self.config.proposer_duty_enabled() {
            match self.beacon.proposer_duties(epoch) {
                Ok(d) => self.emit_proposer_duties(&d).await,
                Err(e) => tracing::error!(module = "sentry", error = %e, "Failed to obtain proposer duties"),
            }
        }
        self.spawn_subscriptions();
        if self.config.beacon_blob_enabled() {
            tracing::info!(module = "sentry", "Beacon blob metadata emission enabled");
        }
        crate::schedules::start(self);
        crate::execution::start(self);
        Ok(())
    }

    pub(crate) async fn sync_clock_drift(&self) -> Result<()> {
        let client = rsntp::AsyncSntpClient::new();
        let result = client.synchronize(self.config.ntp_server.as_str()).await?;
        let offset = result.clock_offset();
        let ms = (offset.as_secs_f64() * 1000.0).round() as i64;
        let drift = ms * 1_000_000;
        self.clock_drift_ms.store(ms, Ordering::Relaxed);
        tracing::debug!(module = "sentry", drift, "Updated clock drift");
        if ms.abs() > 2000 {
            tracing::warn!(
                module = "sentry",
                drift,
                "Large clock drift detected, consider configuring an NTP server on your instance"
            );
        }
        Ok(())
    }

    pub(crate) fn print_summary(&self, interval: Duration) {
        let mut counts: Vec<(String, u64)> = self
            .stream_counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(k, v)| (k.clone(), v.swap(0, Ordering::Relaxed)))
            .filter(|(_, c)| *c > 0)
            .collect();
        counts.sort_by_key(|c| std::cmp::Reverse(c.1));
        let stream = counts
            .iter()
            .map(|(t, c)| format!("{t}: {c}"))
            .collect::<Vec<_>>()
            .join(", ");
        let syncing = self
            .beacon
            .syncing()
            .map_or_else(|| "unknown".to_string(), |s| s.to_string());
        tracing::info!(
            module = "sentry",
            events_exported = self.exported.swap(0, Ordering::Relaxed),
            events_failed = self.failed_since_last_summary(),
            node_is_healthy = self.beacon.healthy(),
            node_is_syncing = %syncing,
            event_stream_events = %stream,
            "Summary of the last {}",
            duration::format(interval)
        );
    }

    fn failed_since_last_summary(&self) -> u64 {
        let failed: u64 = self.sinks.iter().map(|sink| sink.failed_items()).sum();
        failed.saturating_sub(self.failed_reported.swap(failed, Ordering::Relaxed))
    }

    pub(crate) fn spawn_producer<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let handle = tokio::spawn(fut).abort_handle();
        self.producers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(handle);
    }

    fn spawn_subscription<F>(&self, fut: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.subscriptions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(tokio::spawn(fut));
    }

    async fn stop_subscriptions(&self) {
        let _ = self.drain_deadline.set(Instant::now() + SUBSCRIPTION_DRAIN);
        self.stopping.cancel();
        let subscriptions = std::mem::take(
            &mut *self
                .subscriptions
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        let aborts: Vec<_> = subscriptions
            .iter()
            .map(tokio::task::JoinHandle::abort_handle)
            .collect();
        if tokio::time::timeout(2 * SUBSCRIPTION_DRAIN, futures::future::join_all(subscriptions))
            .await
            .is_err()
        {
            tracing::error!(
                module = "sentry",
                "Event stream subscriptions did not stop in time"
            );
            for abort in aborts {
                abort.abort();
            }
        }
    }

    pub(crate) async fn shutdown(&self) -> Result<()> {
        self.stop_subscriptions().await;
        for handle in self
            .producers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain(..)
        {
            handle.abort();
        }
        self.execution.shutdown().await;
        let receiver = self
            .otlp
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(receiver) = receiver {
            receiver.stop().await;
        }
        tracing::info!(module = "sentry", "Flushing sinks");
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
        for e in &errs {
            tracing::error!(module = "sentry", error = %e, "Shutdown step failed");
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(anyhow!(errs.join("\n")))
        }
    }
}

const BLOCK_FETCH_ATTEMPTS: u32 = 3;

const SUBSCRIPTION_DRAIN: Duration = Duration::from_secs(1);

const EVENT_QUEUE: usize = 65_536;

const OVERFLOW_REPORT_INTERVAL: Duration = Duration::from_secs(10);

type Queue = mpsc::Sender<(sse::Message, Stamp)>;

struct Overflow {
    dropped: u64,
    reported: Instant,
}

impl Overflow {
    fn new() -> Self {
        Self {
            dropped: 0,
            reported: Instant::now(),
        }
    }
}

enum Attempt {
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

pub(crate) fn client_from_string(version: &str) -> String {
    const IDS: &[&str] = &[
        "tysm",
        "caplin",
        "lighthouse",
        "nimbus",
        "teku",
        "prysm",
        "lodestar",
        "grandine",
        "silver",
        "geth",
        "besu",
        "nethermind",
        "erigon",
        "reth",
        "ethereumjs",
        "ethrex",
    ];
    let lower = version.to_lowercase();
    if let Some(id) = IDS.iter().find(|id| lower.contains(*id)) {
        return (*id).to_string();
    }
    if let Some((name, rest)) = lower.split_once('/') {
        let valid_name = name.len() >= 2
            && name.len() <= 32
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        let rest = rest.strip_prefix('v').unwrap_or(rest);
        if valid_name && rest.starts_with(|c: char| c.is_ascii_digit()) {
            return name.to_string();
        }
    }
    "unknown".to_string()
}

#[cfg(test)]
mod tests {
    use xatu_common::{
        filter::EventFilterConfig,
        output::BatchSink,
        processor::{ItemExporter, Options, ShippingMethod},
    };

    use crate::config::{EnabledConfig, EthereumConfig};

    use super::*;

    #[derive(Default)]
    struct Recorder(Mutex<Vec<xatu_common::output::Event>>);

    #[async_trait::async_trait]
    impl Sink for Recorder {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "recorder"
        }
        fn name(&self) -> &'static str {
            "recorder"
        }
        async fn handle_new_decorated_events(&self, events: Vec<xatu_common::output::Event>) -> Result<()> {
            self.0.lock().unwrap().extend(events);
            Ok(())
        }
    }

    struct Admits(Admission, Option<xatu_common::processor::WriteError>);

    #[async_trait::async_trait]
    impl Sink for Admits {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "admits"
        }
        fn name(&self) -> &'static str {
            "admits"
        }
        async fn handle_new_decorated_events(&self, _: Vec<xatu_common::output::Event>) -> Result<()> {
            Ok(())
        }
        async fn admit_decorated_event(&self, _: xatu_common::output::Event) -> (Admission, Result<()>) {
            let result = match (self.0, self.1) {
                (_, Some(e)) => Err(e.into()),
                (Admission::Rejected, None) => Err(anyhow!("export failed")),
                _ => Ok(()),
            };
            (self.0, result)
        }
    }

    #[tokio::test]
    async fn otlp_admission_combines_every_sink() {
        use xatu_common::processor::WriteError::{QueueFull, ShuttingDown};
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: "http://127.0.0.1:1".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::new(&config.ethereum, false, false).unwrap();
        let sink = |a, e| Arc::new(Admits(a, e)) as Arc<dyn Sink>;
        let cases = [
            (vec![], otlp::Admission::Unknown),
            (vec![sink(Admission::Admitted, None)], otlp::Admission::Admitted),
            (
                vec![sink(Admission::Admitted, None), sink(Admission::Filtered, None)],
                otlp::Admission::Admitted,
            ),
            (vec![sink(Admission::Filtered, None)], otlp::Admission::Filtered),
            (
                vec![sink(Admission::Admitted, None), sink(Admission::Unknown, None)],
                otlp::Admission::Unknown,
            ),
            (vec![sink(Admission::Rejected, None)], otlp::Admission::Rejected),
            (
                vec![
                    sink(Admission::Rejected, Some(QueueFull)),
                    sink(Admission::Filtered, None),
                ],
                otlp::Admission::Unavailable,
            ),
            (
                vec![sink(Admission::Rejected, Some(ShuttingDown))],
                otlp::Admission::Unavailable,
            ),
            (
                vec![
                    sink(Admission::Rejected, Some(QueueFull)),
                    sink(Admission::Admitted, None),
                ],
                otlp::Admission::Incomplete,
            ),
            (
                vec![sink(Admission::Unknown, None), sink(Admission::Rejected, None)],
                otlp::Admission::Incomplete,
            ),
        ];
        for (sinks, want) in cases {
            let n = sinks.len();
            let sentry = Sentry::new(config.clone(), String::new(), beacon.clone(), sinks);
            let got = sentry
                .admit_otlp_event(
                    DecoratedEvent::default(),
                    Arc::default(),
                    CancellationToken::new(),
                )
                .await;
            assert_eq!(got, want, "{n} sinks");
        }
        let sentry = Sentry::new(
            config.clone(),
            String::new(),
            beacon.clone(),
            vec![sink(Admission::Admitted, None)],
        );
        let cancelled = CancellationToken::new();
        cancelled.cancel();
        assert_eq!(
            sentry
                .admit_otlp_event(DecoratedEvent::default(), Arc::default(), cancelled)
                .await,
            otlp::Admission::Unavailable
        );
    }

    async fn serve(reply: &'static [u8]) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0u8; 4096]).await;
                let _ = stream.write_all(reply).await;
            }
        });
        port
    }

    fn assert_no_secrets(err: &str) {
        for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
            assert!(!err.contains(secret), "{secret} in {err}");
        }
    }

    #[tokio::test]
    async fn beacon_request_errors_leave_out_the_address() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = closed.local_addr().unwrap().port();
        drop(closed);
        let unauthorized = serve(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n").await;
        for port in [refused, unauthorized] {
            let config = Config {
                ethereum: EthereumConfig {
                    beacon_node_address: format!(
                        "http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET?key=QUERYSECRET"
                    ),
                    ..Default::default()
                },
                ..Default::default()
            };
            let (beacon, _) = BeaconNode::new(&config.ethereum, false, false).unwrap();
            let sentry = Sentry::new(config, String::new(), beacon.clone(), Vec::new());
            let (queue, _received) = mpsc::channel(1);
            let url = beacon.url("/eth/v1/events?topics=head");
            let Attempt::Failed(err) = sentry
                .stream_events(&url, "head", &queue, &mut Overflow::new())
                .await
            else {
                unreachable!("event stream from port {port} did not fail");
            };
            assert_no_secrets(&err);
            if port == refused {
                let Err(err) = crate::produce_block_v4::produce(&beacon, 1, "0x00").await else {
                    unreachable!("block proposal from port {port} did not fail");
                };
                assert_no_secrets(&format!("{err:#}"));
            }
        }
    }

    #[tokio::test]
    async fn each_beacon_committee_is_emitted_once_per_epoch() {
        let genesis_time = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 1000;
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
                override_network_name: "mocknet".to_string(),
                ..Default::default()
            },
            beacon_committees: Some(EnabledConfig { enabled: true }),
            proposer_duty: Some(EnabledConfig { enabled: false }),
            ..Default::default()
        };
        let (beacon, duties) = BeaconNode::new(&config.ethereum, true, false).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let recorder = Arc::new(Recorder::default());
        let sentry = Sentry::new(config, String::new(), beacon.clone(), vec![recorder.clone()]);
        sentry.spawn_duty_watcher(duties, Arc::new(std::sync::atomic::AtomicBool::new(true)));
        let w = beacon.wallclock().unwrap().clone();
        let first = w.current_epoch();
        sentry
            .emit_committees(first, &beacon.attestation_duties(first).unwrap())
            .await;
        let after_two_refetches = w
            .epoch_start(first + 2)
            .duration_since(SystemTime::now())
            .unwrap_or_default()
            + Duration::from_secs(1);
        tokio::time::sleep(after_two_refetches).await;

        let mut emitted: HashMap<(u64, u64, u64), usize> = HashMap::new();
        for event in recorder.0.lock().unwrap().iter() {
            let Some(Data::EthV1BeaconCommittee(c)) = &event.data else {
                continue;
            };
            let slot = c.slot.unwrap().value;
            *emitted
                .entry((w.epoch_of_slot(slot), slot, c.index.unwrap().value))
                .or_default() += 1;
        }
        let epochs: std::collections::BTreeSet<u64> = emitted.keys().map(|k| k.0).collect();
        assert!(
            (first..=first + 2).all(|e| epochs.contains(&e)),
            "epochs {epochs:?} from {first}"
        );
        assert!(
            emitted.values().all(|n| *n == 1),
            "{:?}",
            emitted.iter().filter(|(_, n)| **n > 1).collect::<Vec<_>>()
        );
    }

    struct Unavailable;

    #[async_trait::async_trait]
    impl ItemExporter<DecoratedEvent> for Unavailable {
        async fn export_items(&self, _: &[Arc<DecoratedEvent>]) -> Result<()> {
            Err(anyhow!("ingester unavailable"))
        }
    }

    #[tokio::test]
    async fn summary_reports_each_failed_export_once() {
        let opts = Options {
            max_queue_size: 100,
            batch_timeout: Duration::from_secs(5),
            export_timeout: Duration::ZERO,
            max_export_batch_size: 10,
            shipping_method: ShippingMethod::Sync,
            workers: 1,
        };
        let failing = Arc::new(
            BatchSink::new(
                "summary",
                "unavailable",
                &EventFilterConfig::default(),
                Arc::new(Unavailable),
                opts,
            )
            .unwrap(),
        );
        let config = Config {
            ethereum: EthereumConfig {
                beacon_node_address: "http://127.0.0.1:1".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };
        let (beacon, _) = BeaconNode::new(&config.ethereum, false, false).unwrap();
        let sentry = Sentry::new(
            config,
            String::new(),
            beacon,
            vec![failing.clone(), Arc::new(Recorder::default())],
        );
        failing.start().await.unwrap();
        let write = |n: usize| {
            failing.handle_new_decorated_events((0..n).map(|_| Arc::new(DecoratedEvent::default())).collect())
        };

        assert!(write(4).await.is_err());
        assert_eq!(sentry.failed_since_last_summary(), 4);
        assert!(write(3).await.is_err());
        assert_eq!(sentry.failed_since_last_summary(), 3);
        assert_eq!(sentry.failed_since_last_summary(), 0);
        let failed: Vec<String> = xatu_common::metrics::gather_text()
            .lines()
            .filter(|l| {
                l.starts_with("xatu_processor_items_failed_total") && l.contains("_unavailable_summary")
            })
            .map(str::to_string)
            .collect();
        assert_eq!(
            failed,
            ["xatu_processor_items_failed_total{processor=\"xatu_output_unavailable_summary\"} 7"]
        );
    }

    #[test]
    fn client_names_match_ethcore() {
        assert_eq!(
            client_from_string("Lighthouse/v8.0.0-abc/x86_64-linux"),
            "lighthouse"
        );
        assert_eq!(client_from_string("Prysm/v6.0.0"), "prysm");
        assert_eq!(client_from_string("foo/v1.2"), "foo");
        assert_eq!(client_from_string("whatever"), "unknown");
    }
}
