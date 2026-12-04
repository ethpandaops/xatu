mod convert;
mod gossip;
mod libp2p;
mod rpc;

use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use anyhow::Result;
use xatu_proto::{
    pbjson_types::StringValue,
    xatu::{
        ClientMeta, DecoratedEvent, Event, Meta, client_meta::AdditionalData, decorated_event::Data,
        event::Name,
    },
};

use crate::{
    config::EventConfig,
    duties::Duties,
    event::TraceEvent,
    metrics::Metrics,
    sharding::{Reason, TopicConfigMemo, UnifiedSharder},
    util::{i64v, sv, timestamp},
    wallclock::Wallclock,
};

pub const UNKNOWN: &str = "unknown";

/// Turns Hermes trace events into decorated events.
pub struct Processor {
    duties: Arc<Duties>,
    metrics: Metrics,
    client_meta: ClientMeta,
    network: String,
    sharder: UnifiedSharder,
    wallclock: Wallclock,
    clock_drift: Arc<AtomicI64>,
    events: EventConfig,
}

/// A batch handed to the output handler: `HandleDecoratedEvent` or `HandleDecoratedEvents`.
pub type Emitted = Vec<DecoratedEvent>;

pub struct ProcessorParts {
    pub duties: Arc<Duties>,
    pub metrics: Metrics,
    pub client_meta: ClientMeta,
    pub sharder: UnifiedSharder,
    pub wallclock: Wallclock,
    /// Clock drift in nanoseconds, shared with the NTP sync that updates it.
    pub clock_drift: Arc<AtomicI64>,
    pub events: EventConfig,
}

pub fn network_id(meta: &ClientMeta) -> String {
    let id = meta
        .ethereum
        .as_ref()
        .and_then(|e| e.network.as_ref())
        .map_or(0, |n| n.id);
    if id == 0 {
        UNKNOWN.to_string()
    } else {
        id.to_string()
    }
}

pub(crate) struct FilteredMessage {
    pub message_id: Option<StringValue>,
    pub original_index: u32,
}

pub(crate) enum RpcMetaFilter<'a> {
    Messages(Vec<(Option<&'a StringValue>, Option<&'a StringValue>)>),
    Topics(Vec<Option<&'a StringValue>>),
    Ids(&'a [StringValue]),
}

impl Processor {
    pub fn new(parts: ProcessorParts) -> Self {
        let network = network_id(&parts.client_meta);
        Self {
            duties: parts.duties,
            metrics: parts.metrics,
            client_meta: parts.client_meta,
            network,
            sharder: parts.sharder,
            wallclock: parts.wallclock,
            clock_drift: parts.clock_drift,
            events: parts.events,
        }
    }

    pub fn network(&self) -> &str {
        &self.network
    }

    /// `HandleHermesEvent`: routes a trace event and returns the batches to output.
    pub fn handle_hermes_event(&self, event: &TraceEvent) -> Result<Vec<Emitted>> {
        tracing::trace!(module = crate::MODULE, component = "processor", r#type = %event.kind, "Received Hermes event");
        let trace_meta = xatu_proto::xatu::libp2p::TraceEventMetadata {
            peer_id: sv(event.peer_id.clone()),
        };
        match event.kind.as_str() {
            "HANDLE_MESSAGE" => self.handle_gossipsub_event(event),
            "GOSSIPSUB_MESSAGE_PAYLOAD" => self.handle_message_payload_event(event),
            "GOSSIPSUB_PARTIAL_DATA_COLUMN"
            | "GOSSIPSUB_PARTIAL_DATA_COLUMN_OUTCOME"
            | "DATA_COLUMN_COMPLETED" => self.handle_partial_event(event),
            "PUBLISH_MESSAGE" | "REJECT_MESSAGE" | "DUPLICATE_MESSAGE" | "DELIVER_MESSAGE" | "RECV_RPC"
            | "SEND_RPC" | "DROP_RPC" | "JOIN" | "LEAVE" | "GRAFT" | "PRUNE" => {
                self.handle_libp2p_event(event, &trace_meta)
            }
            "CONNECTED" | "DISCONNECTED" | "SYNTHETIC_HEARTBEAT" | "IDENTIFY" => {
                self.handle_libp2p_core_event(event, &trace_meta)
            }
            "HANDLE_METADATA"
            | "HANDLE_STATUS"
            | "REQUEST_GOODBYE"
            | "CUSTODY_PROBE"
            | "CONSENSUS_ENGINE_API_NEWPAYLOAD"
            | "CONSENSUS_ENGINE_API_GETBLOBS"
            | "BEACON_SYNTHETIC_PAYLOAD_STATUS_RESOLVED"
            | "BEACON_SYNTHETIC_BUILDER_PENDING_PAYMENT_SETTLEMENT"
            | "BEACON_SYNTHETIC_PAYLOAD_ATTESTATION_PROCESSED" => self.handle_rpc_event(event, &trace_meta),
            other => {
                tracing::debug!(module = crate::MODULE, component = "processor", r#type = %other, "unsupported Hermes event");
                Ok(Vec::new())
            }
        }
    }

    fn meta_with(&self, additional: AdditionalData) -> ClientMeta {
        let mut meta = self.client_meta.clone();
        let drift_ms = self.clock_drift.load(Ordering::Relaxed) / 1_000_000;
        meta.clock_drift = drift_ms as u64;
        meta.clock_drift_ms = i64v(drift_ms);
        meta.additional_data = Some(additional);
        meta
    }

    fn decorated(&self, name: Name, event: &TraceEvent, client: ClientMeta, data: Data) -> DecoratedEvent {
        decorated_at(name, self.adjusted(event.timestamp_ns), new_id(), client, data)
    }

    fn adjusted(&self, ns: i128) -> i128 {
        ns + i128::from(self.clock_drift.load(Ordering::Relaxed))
    }

    fn gate(&self, enabled: bool, event: &TraceEvent, name: Name) -> bool {
        if !enabled {
            return false;
        }
        self.metrics.add_event(name.as_str_name(), &self.network);
        self.should_trace_message(event, name)
    }

    fn should_trace_message(&self, event: &TraceEvent, name: Name) -> bool {
        let label = name.as_str_name();
        if !self.sharder.enabled() {
            self.metrics.add_processed_message(1, label, &self.network);
            return true;
        }
        let topic = event.first_topic();
        let (ok, reason) = self.sharder.should_process(name, event.msg_id(), &topic);
        self.metrics
            .add_sharding_decision(1, label, &reason, &self.network);
        if ok {
            self.metrics.add_processed_message(1, label, &self.network);
        } else {
            self.metrics.add_skipped_message(1, label, &self.network);
        }
        ok
    }

    fn should_trace_rpc_meta(&self, name: Name, messages: &RpcMetaFilter<'_>) -> Vec<FilteredMessage> {
        let label = name.as_str_name();
        let mut out = Vec::new();
        if !self.sharder.enabled() {
            let mut push = |id: Option<&StringValue>, i: usize| {
                out.push(FilteredMessage {
                    message_id: id.cloned(),
                    original_index: i as u32,
                });
            };
            match messages {
                RpcMetaFilter::Messages(msgs) => {
                    for (i, (id, _)) in msgs.iter().enumerate() {
                        if id.is_some() {
                            push(*id, i);
                        }
                    }
                }
                RpcMetaFilter::Topics(topics) => {
                    for i in 0..topics.len() {
                        push(None, i);
                    }
                }
                RpcMetaFilter::Ids(ids) => {
                    for (i, id) in ids.iter().enumerate() {
                        push(Some(id), i);
                    }
                }
            }
            if !out.is_empty() {
                self.metrics
                    .add_processed_message(out.len() as u64, label, &self.network);
            }
            return out;
        }
        let mut skipped = 0;
        let mut reasons: Vec<(Reason, u64)> = Vec::new();
        let mut memo = TopicConfigMemo::default();
        let mut decide = |id: Option<&StringValue>, msg_id: &str, topic: &str, i: usize| {
            let (ok, reason) = self.sharder.should_process_memo(name, msg_id, topic, &mut memo);
            match reasons.iter_mut().find(|(r, _)| *r == reason) {
                Some((_, n)) => *n += 1,
                None => reasons.push((reason, 1)),
            }
            if ok {
                out.push(FilteredMessage {
                    message_id: id.cloned(),
                    original_index: i as u32,
                });
            } else {
                skipped += 1;
            }
        };
        match messages {
            RpcMetaFilter::Messages(msgs) => {
                for (i, (id, topic)) in msgs.iter().enumerate() {
                    let Some(id) = id.filter(|v| !v.value.is_empty()) else {
                        continue;
                    };
                    let topic = topic.map_or("", |t| t.value.as_str());
                    decide(Some(id), &id.value, topic, i);
                }
            }
            RpcMetaFilter::Topics(topics) => {
                for (i, topic) in topics.iter().enumerate() {
                    let topic = topic.map_or("", |t| t.value.as_str());
                    decide(None, "", topic, i);
                }
            }
            RpcMetaFilter::Ids(ids) => {
                for (i, id) in ids.iter().enumerate() {
                    if id.value.is_empty() {
                        continue;
                    }
                    decide(Some(id), &id.value, "", i);
                }
            }
        }
        for (reason, n) in &reasons {
            self.metrics
                .add_sharding_decision(*n, label, reason, &self.network);
        }
        if !out.is_empty() {
            self.metrics
                .add_processed_message(out.len() as u64, label, &self.network);
        }
        if skipped > 0 {
            self.metrics.add_skipped_message(skipped, label, &self.network);
        }
        out
    }
}

pub(crate) fn decorated_at(
    name: Name,
    at_ns: i128,
    id: String,
    client: ClientMeta,
    data: Data,
) -> DecoratedEvent {
    DecoratedEvent {
        event: Some(Event {
            name: name as i32,
            date_time: Some(timestamp(at_ns)),
            id,
        }),
        meta: Some(Meta {
            client: Some(client),
            server: None,
        }),
        data: Some(data),
    }
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "lets every handler end in the emitted event"
)]
pub(crate) fn single(event: DecoratedEvent) -> Result<Vec<Emitted>> {
    Ok(vec![vec![event]])
}

pub(crate) fn invalid(what: &str) -> anyhow::Error {
    anyhow::anyhow!("invalid payload type for {what}")
}
