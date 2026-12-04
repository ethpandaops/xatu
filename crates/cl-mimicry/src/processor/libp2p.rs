use anyhow::{Context, Result};
use xatu_proto::{
    pbjson_types::StringValue,
    xatu::{
        DecoratedEvent,
        client_meta::{
            AdditionalData as AD, AdditionalLibP2pTraceConnectedData,
            AdditionalLibP2pTraceDeliverMessageData, AdditionalLibP2pTraceDisconnectedData,
            AdditionalLibP2pTraceDropRpcData, AdditionalLibP2pTraceDuplicateMessageData,
            AdditionalLibP2pTraceGraftData, AdditionalLibP2pTraceIdentifyData, AdditionalLibP2pTraceJoinData,
            AdditionalLibP2pTraceLeaveData, AdditionalLibP2pTracePruneData,
            AdditionalLibP2pTracePublishMessageData, AdditionalLibP2pTraceRecvRpcData,
            AdditionalLibP2pTraceRejectMessageData, AdditionalLibP2pTraceRpcMetaControlGraftData,
            AdditionalLibP2pTraceRpcMetaControlIDontWantData, AdditionalLibP2pTraceRpcMetaControlIHaveData,
            AdditionalLibP2pTraceRpcMetaControlIWantData, AdditionalLibP2pTraceRpcMetaControlPruneData,
            AdditionalLibP2pTraceRpcMetaMessageData, AdditionalLibP2pTraceRpcMetaSubscriptionData,
            AdditionalLibP2pTraceSendRpcData, AdditionalLibP2pTraceSyntheticHeartbeatData,
        },
        decorated_event::Data as D,
        event::Name,
        libp2p::{
            Connected, ControlGraftMetaItem, ControlIDontWantMetaItem, ControlIHaveMetaItem,
            ControlIWantMetaItem, ControlPruneMetaItem, Disconnected, DropRpc, Identify, MessageMetaItem,
            RecvRpc, RpcMeta as ProtoRpcMeta, SendRpc, SubMetaItem, SyntheticHeartbeat, TraceEventMetadata,
        },
    },
};

use super::{Emitted, Processor, RpcMetaFilter, convert, decorated_at, invalid, new_id, single};
use crate::{
    event::{Payload, TraceEvent},
    util::{boolv, i64v, sv, timestamp, u32v},
};

#[derive(Clone, Copy)]
enum RpcKind {
    Recv,
    Send,
    Drop,
}

impl Processor {
    pub(super) fn handle_libp2p_event(
        &self,
        event: &TraceEvent,
        tm: &TraceEventMetadata,
    ) -> Result<Vec<Emitted>> {
        let e = &self.events;
        let tm = Some(tm.clone());
        match event.kind.as_str() {
            "RECV_RPC" => self.handle_rpc(event, tm.as_ref(), RpcKind::Recv),
            "SEND_RPC" => self.handle_rpc(event, tm.as_ref(), RpcKind::Send),
            "DROP_RPC" => self.handle_rpc(event, tm.as_ref(), RpcKind::Drop),
            "JOIN" => {
                if !self.gate(e.join_enabled, event, Name::Libp2pTraceJoin) {
                    return Ok(Vec::new());
                }
                let data = convert::join(event).context("failed to convert event to join event")?;
                let meta = self.meta_with(AD::Libp2pTraceJoin(AdditionalLibP2pTraceJoinData {
                    metadata: tm,
                    local_peer_id: event.peer_id.clone(),
                }));
                single(self.decorated(Name::Libp2pTraceJoin, event, meta, D::Libp2pTraceJoin(data)))
            }
            "LEAVE" => {
                if !self.gate(e.leave_enabled, event, Name::Libp2pTraceLeave) {
                    return Ok(Vec::new());
                }
                let data = convert::leave(event).context("failed to convert event to leave event")?;
                let meta = self.meta_with(AD::Libp2pTraceLeave(AdditionalLibP2pTraceLeaveData {
                    metadata: tm,
                    local_peer_id: event.peer_id.clone(),
                }));
                single(self.decorated(Name::Libp2pTraceLeave, event, meta, D::Libp2pTraceLeave(data)))
            }
            "GRAFT" => {
                if !self.gate(e.graft_enabled, event, Name::Libp2pTraceGraft) {
                    return Ok(Vec::new());
                }
                let data = convert::graft(event).context("failed to convert event to graft event")?;
                let meta = self.meta_with(AD::Libp2pTraceGraft(AdditionalLibP2pTraceGraftData {
                    metadata: tm,
                }));
                single(self.decorated(Name::Libp2pTraceGraft, event, meta, D::Libp2pTraceGraft(data)))
            }
            "PRUNE" => {
                if !self.gate(e.prune_enabled, event, Name::Libp2pTracePrune) {
                    return Ok(Vec::new());
                }
                let data = convert::prune(event).context("failed to convert event to prune event")?;
                let meta = self.meta_with(AD::Libp2pTracePrune(AdditionalLibP2pTracePruneData {
                    metadata: tm,
                }));
                single(self.decorated(Name::Libp2pTracePrune, event, meta, D::Libp2pTracePrune(data)))
            }
            "PUBLISH_MESSAGE" => {
                if !self.gate(e.publish_message_enabled, event, Name::Libp2pTracePublishMessage) {
                    return Ok(Vec::new());
                }
                let data = convert::publish_message(event)
                    .context("failed to convert event to publish message event")?;
                let meta = self.meta_with(AD::Libp2pTracePublishMessage(
                    AdditionalLibP2pTracePublishMessageData { metadata: tm },
                ));
                single(self.decorated(
                    Name::Libp2pTracePublishMessage,
                    event,
                    meta,
                    D::Libp2pTracePublishMessage(data),
                ))
            }
            "REJECT_MESSAGE" => {
                if !self.gate(e.reject_message_enabled, event, Name::Libp2pTraceRejectMessage) {
                    return Ok(Vec::new());
                }
                let data = convert::reject_message(event)
                    .context("failed to convert event to reject message event")?;
                let meta = self.meta_with(AD::Libp2pTraceRejectMessage(
                    AdditionalLibP2pTraceRejectMessageData { metadata: tm },
                ));
                single(self.decorated(
                    Name::Libp2pTraceRejectMessage,
                    event,
                    meta,
                    D::Libp2pTraceRejectMessage(data),
                ))
            }
            "DUPLICATE_MESSAGE" => {
                if !self.gate(
                    e.duplicate_message_enabled,
                    event,
                    Name::Libp2pTraceDuplicateMessage,
                ) {
                    return Ok(Vec::new());
                }
                let data = convert::duplicate_message(event)
                    .context("failed to convert event to duplicate message event")?;
                let meta = self.meta_with(AD::Libp2pTraceDuplicateMessage(
                    AdditionalLibP2pTraceDuplicateMessageData { metadata: tm },
                ));
                single(self.decorated(
                    Name::Libp2pTraceDuplicateMessage,
                    event,
                    meta,
                    D::Libp2pTraceDuplicateMessage(data),
                ))
            }
            "DELIVER_MESSAGE" => {
                if !self.gate(e.deliver_message_enabled, event, Name::Libp2pTraceDeliverMessage) {
                    return Ok(Vec::new());
                }
                let data = convert::deliver_message(event)
                    .context("failed to convert event to deliver message event")?;
                let meta = self.meta_with(AD::Libp2pTraceDeliverMessage(
                    AdditionalLibP2pTraceDeliverMessageData { metadata: tm },
                ));
                single(self.decorated(
                    Name::Libp2pTraceDeliverMessage,
                    event,
                    meta,
                    D::Libp2pTraceDeliverMessage(data),
                ))
            }
            _ => Ok(Vec::new()),
        }
    }

    fn handle_rpc(
        &self,
        event: &TraceEvent,
        tm: Option<&TraceEventMetadata>,
        kind: RpcKind,
    ) -> Result<Vec<Emitted>> {
        let root_id = new_id();
        let payload = convert::rpc_meta(event).context("failed to convert event to deliver message event")?;
        let full = convert::proto_rpc_meta(payload);
        let peer = sv(payload.peer_id.clone());
        let root_meta = ProtoRpcMeta {
            peer_id: peer.clone(),
            ..Default::default()
        };
        let (name, enabled, additional, data) = match kind {
            RpcKind::Recv => (
                Name::Libp2pTraceRecvRpc,
                self.events.recv_rpc_enabled,
                AD::Libp2pTraceRecvRpc(AdditionalLibP2pTraceRecvRpcData {
                    metadata: tm.cloned(),
                }),
                D::Libp2pTraceRecvRpc(RecvRpc {
                    peer_id: peer.clone(),
                    meta: Some(root_meta),
                }),
            ),
            RpcKind::Send => (
                Name::Libp2pTraceSendRpc,
                self.events.send_rpc_enabled,
                AD::Libp2pTraceSendRpc(AdditionalLibP2pTraceSendRpcData {
                    metadata: tm.cloned(),
                }),
                D::Libp2pTraceSendRpc(SendRpc {
                    peer_id: peer.clone(),
                    meta: Some(root_meta),
                }),
            ),
            RpcKind::Drop => (
                Name::Libp2pTraceDropRpc,
                self.events.drop_rpc_enabled,
                AD::Libp2pTraceDropRpc(AdditionalLibP2pTraceDropRpcData {
                    metadata: tm.cloned(),
                }),
                D::Libp2pTraceDropRpc(DropRpc {
                    peer_id: peer.clone(),
                    meta: Some(root_meta),
                }),
            ),
        };
        let root = decorated_at(
            name,
            self.adjusted(event.timestamp_ns),
            root_id.clone(),
            self.meta_with(additional),
            data,
        );
        let children = self.parse_rpc_meta(&root_id, &payload.peer_id, tm, event, &full);
        if children.is_empty() {
            return Ok(Vec::new());
        }
        let mut out = Vec::with_capacity(children.len() + 1);
        if enabled {
            self.metrics.add_event(name.as_str_name(), &self.network);
            if self.should_trace_message(event, name) {
                out.push(root);
            }
        }
        out.extend(children);
        Ok(vec![out])
    }

    fn parse_rpc_meta(
        &self,
        root_id: &str,
        peer_id: &str,
        tm: Option<&TraceEventMetadata>,
        event: &TraceEvent,
        data: &ProtoRpcMeta,
    ) -> Vec<DecoratedEvent> {
        let mut out = Vec::new();
        let at = self.adjusted(event.timestamp_ns);
        let root = sv(root_id);
        let peer = sv(peer_id);
        let e = &self.events;
        if let Some(control) = &data.control {
            if e.rpc_meta_control_i_have_enabled {
                let meta = self.meta_with(AD::Libp2pTraceRpcMetaControlIhave(
                    AdditionalLibP2pTraceRpcMetaControlIHaveData {
                        metadata: tm.cloned(),
                    },
                ));
                let name = Name::Libp2pTraceRpcMetaControlIhave;
                for (ci, ihave) in control.ihave.iter().enumerate() {
                    let infos = ihave
                        .message_ids
                        .iter()
                        .map(|id| (Some(id), ihave.topic_id.as_ref()))
                        .collect();
                    for m in self.should_trace_rpc_meta(name, &RpcMetaFilter::Messages(infos)) {
                        out.push(decorated_at(
                            name,
                            at,
                            new_id(),
                            meta.clone(),
                            D::Libp2pTraceRpcMetaControlIhave(ControlIHaveMetaItem {
                                root_event_id: root.clone(),
                                peer_id: peer.clone(),
                                topic: ihave.topic_id.clone(),
                                message_id: m.message_id,
                                message_index: u32v(m.original_index),
                                control_index: u32v(ci as u32),
                            }),
                        ));
                    }
                }
            }
            if e.rpc_meta_control_i_want_enabled {
                let meta = self.meta_with(AD::Libp2pTraceRpcMetaControlIwant(
                    AdditionalLibP2pTraceRpcMetaControlIWantData {
                        metadata: tm.cloned(),
                    },
                ));
                let name = Name::Libp2pTraceRpcMetaControlIwant;
                for (ci, iwant) in control.iwant.iter().enumerate() {
                    for m in self.should_trace_rpc_meta(name, &RpcMetaFilter::Ids(&iwant.message_ids)) {
                        out.push(decorated_at(
                            name,
                            at,
                            new_id(),
                            meta.clone(),
                            D::Libp2pTraceRpcMetaControlIwant(ControlIWantMetaItem {
                                root_event_id: root.clone(),
                                peer_id: peer.clone(),
                                message_id: m.message_id,
                                message_index: u32v(m.original_index),
                                control_index: u32v(ci as u32),
                            }),
                        ));
                    }
                }
            }
            if e.rpc_meta_control_i_dont_want_enabled {
                let meta = self.meta_with(AD::Libp2pTraceRpcMetaControlIdontwant(
                    AdditionalLibP2pTraceRpcMetaControlIDontWantData {
                        metadata: tm.cloned(),
                    },
                ));
                let name = Name::Libp2pTraceRpcMetaControlIdontwant;
                for (ci, idw) in control.idontwant.iter().enumerate() {
                    for m in self.should_trace_rpc_meta(name, &RpcMetaFilter::Ids(&idw.message_ids)) {
                        out.push(decorated_at(
                            name,
                            at,
                            new_id(),
                            meta.clone(),
                            D::Libp2pTraceRpcMetaControlIdontwant(ControlIDontWantMetaItem {
                                root_event_id: root.clone(),
                                peer_id: peer.clone(),
                                message_id: m.message_id,
                                message_index: u32v(m.original_index),
                                control_index: u32v(ci as u32),
                            }),
                        ));
                    }
                }
            }
            if e.rpc_meta_control_graft_enabled {
                let meta = self.meta_with(AD::Libp2pTraceRpcMetaControlGraft(
                    AdditionalLibP2pTraceRpcMetaControlGraftData {
                        metadata: tm.cloned(),
                    },
                ));
                let name = Name::Libp2pTraceRpcMetaControlGraft;
                for (ci, graft) in control.graft.iter().enumerate() {
                    let filter = RpcMetaFilter::Topics(vec![graft.topic_id.as_ref()]);
                    if self.should_trace_rpc_meta(name, &filter).is_empty() {
                        continue;
                    }
                    out.push(decorated_at(
                        name,
                        at,
                        new_id(),
                        meta.clone(),
                        D::Libp2pTraceRpcMetaControlGraft(ControlGraftMetaItem {
                            root_event_id: root.clone(),
                            peer_id: peer.clone(),
                            topic: graft.topic_id.clone(),
                            control_index: u32v(ci as u32),
                        }),
                    ));
                }
            }
            if e.rpc_meta_control_prune_enabled {
                let meta = self.meta_with(AD::Libp2pTraceRpcMetaControlPrune(
                    AdditionalLibP2pTraceRpcMetaControlPruneData {
                        metadata: tm.cloned(),
                    },
                ));
                let name = Name::Libp2pTraceRpcMetaControlPrune;
                for (ci, prune) in control.prune.iter().enumerate() {
                    let filter = RpcMetaFilter::Topics(vec![prune.topic_id.as_ref()]);
                    if self.should_trace_rpc_meta(name, &filter).is_empty() {
                        continue;
                    }
                    let item = |graft_peer_id: Option<StringValue>, peer_index: u32| ControlPruneMetaItem {
                        root_event_id: root.clone(),
                        graft_peer_id,
                        peer_id: peer.clone(),
                        topic: prune.topic_id.clone(),
                        peer_index: u32v(peer_index),
                        control_index: u32v(ci as u32),
                    };
                    if prune.peer_ids.is_empty() {
                        out.push(decorated_at(
                            name,
                            at,
                            new_id(),
                            meta.clone(),
                            D::Libp2pTraceRpcMetaControlPrune(item(None, 0)),
                        ));
                    } else {
                        for (pi, pid) in prune.peer_ids.iter().enumerate() {
                            if pid.value.is_empty() {
                                continue;
                            }
                            out.push(decorated_at(
                                name,
                                at,
                                new_id(),
                                meta.clone(),
                                D::Libp2pTraceRpcMetaControlPrune(item(Some(pid.clone()), pi as u32)),
                            ));
                        }
                    }
                }
            }
        }
        if e.rpc_meta_subscription_enabled {
            let meta = self.meta_with(AD::Libp2pTraceRpcMetaSubscription(
                AdditionalLibP2pTraceRpcMetaSubscriptionData {
                    metadata: tm.cloned(),
                },
            ));
            let name = Name::Libp2pTraceRpcMetaSubscription;
            for (ci, sub) in data.subscriptions.iter().enumerate() {
                let filter = RpcMetaFilter::Topics(vec![sub.topic_id.as_ref()]);
                if self.should_trace_rpc_meta(name, &filter).is_empty() {
                    continue;
                }
                out.push(decorated_at(
                    name,
                    at,
                    new_id(),
                    meta.clone(),
                    D::Libp2pTraceRpcMetaSubscription(SubMetaItem {
                        root_event_id: root.clone(),
                        peer_id: peer.clone(),
                        topic_id: sub.topic_id.clone(),
                        subscribe: sub.subscribe,
                        control_index: u32v(ci as u32),
                        requests_partial: sub.requests_partial,
                        supports_sending_partial: sub.supports_sending_partial,
                    }),
                ));
            }
        }
        if e.rpc_meta_message_enabled {
            let meta = self.meta_with(AD::Libp2pTraceRpcMetaMessage(
                AdditionalLibP2pTraceRpcMetaMessageData {
                    metadata: tm.cloned(),
                },
            ));
            let name = Name::Libp2pTraceRpcMetaMessage;
            for (ci, msg) in data.messages.iter().enumerate() {
                let filter = RpcMetaFilter::Messages(vec![(msg.message_id.as_ref(), msg.topic_id.as_ref())]);
                for _ in self.should_trace_rpc_meta(name, &filter) {
                    out.push(decorated_at(
                        name,
                        at,
                        new_id(),
                        meta.clone(),
                        D::Libp2pTraceRpcMetaMessage(MessageMetaItem {
                            root_event_id: root.clone(),
                            peer_id: peer.clone(),
                            message_id: msg.message_id.clone(),
                            topic_id: msg.topic_id.clone(),
                            control_index: u32v(ci as u32),
                        }),
                    ));
                }
            }
        }
        out
    }

    #[expect(
        deprecated,
        reason = "the event still populates the deprecated transient flag"
    )]
    pub(super) fn handle_libp2p_core_event(
        &self,
        event: &TraceEvent,
        tm: &TraceEventMetadata,
    ) -> Result<Vec<Emitted>> {
        let e = &self.events;
        let tm = Some(tm.clone());
        match event.kind.as_str() {
            "CONNECTED" | "DISCONNECTED" => {
                let connected = event.kind == "CONNECTED";
                let (name, enabled) = if connected {
                    (Name::Libp2pTraceConnected, e.connected_enabled)
                } else {
                    (Name::Libp2pTraceDisconnected, e.disconnected_enabled)
                };
                if !self.gate(enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::Connection(c) = &event.payload else {
                    let what = if connected { "Connected" } else { "Disconnected" };
                    return Err(invalid(what)).with_context(|| {
                        format!("failed to convert event to {} event", what.to_lowercase())
                    });
                };
                let opened = Some(timestamp(c.opened));
                if connected {
                    let data = Connected {
                        remote_peer: sv(c.remote_peer.clone()),
                        remote_maddrs: sv(c.remote_maddrs.clone()),
                        agent_version: sv(c.agent_version.clone()),
                        direction: sv(c.direction.clone()),
                        opened,
                        limited: boolv(c.limited),
                        transient: boolv(c.limited),
                    };
                    let meta = self.meta_with(AD::Libp2pTraceConnected(AdditionalLibP2pTraceConnectedData {
                        metadata: tm,
                    }));
                    single(self.decorated(name, event, meta, D::Libp2pTraceConnected(data)))
                } else {
                    let data = Disconnected {
                        remote_peer: sv(c.remote_peer.clone()),
                        remote_maddrs: sv(c.remote_maddrs.clone()),
                        agent_version: sv(c.agent_version.clone()),
                        direction: sv(c.direction.clone()),
                        opened,
                        limited: boolv(c.limited),
                        transient: boolv(c.limited),
                    };
                    let meta = self.meta_with(AD::Libp2pTraceDisconnected(
                        AdditionalLibP2pTraceDisconnectedData { metadata: tm },
                    ));
                    single(self.decorated(name, event, meta, D::Libp2pTraceDisconnected(data)))
                }
            }
            "SYNTHETIC_HEARTBEAT" => {
                let name = Name::Libp2pTraceSyntheticHeartbeat;
                if !self.gate(e.synthetic_heartbeat_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::Heartbeat(h) = &event.payload else {
                    return Err(invalid("SyntheticHeartbeat"))
                        .context("failed to convert event to heartbeat event");
                };
                let data = SyntheticHeartbeat {
                    timestamp: Some(timestamp(event.timestamp_ns)),
                    remote_peer: sv(h.remote_peer.clone()),
                    remote_maddrs: sv(h.remote_maddrs.clone()),
                    latency_ms: i64v(h.latency_ms),
                    agent_version: sv(h.agent_version.clone()),
                    direction: u32v(h.direction),
                    protocols: h.protocols.clone().unwrap_or_default(),
                    connection_age_ns: i64v(h.connection_age_ns),
                };
                let meta = self.meta_with(AD::Libp2pTraceSyntheticHeartbeat(
                    AdditionalLibP2pTraceSyntheticHeartbeatData { metadata: tm },
                ));
                single(self.decorated(name, event, meta, D::Libp2pTraceSyntheticHeartbeat(data)))
            }
            "IDENTIFY" => {
                let name = Name::Libp2pTraceIdentify;
                if !self.gate(e.identify_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::Identify(i) = &event.payload else {
                    return Err(invalid("Identify")).context("failed to convert event to identify event");
                };
                let data = Identify {
                    remote_peer: sv(i.remote_peer.clone()),
                    success: boolv(i.success),
                    error: sv(i.error.clone()),
                    agent_version: sv(i.agent_version.clone()),
                    protocol_version: sv(i.protocol_version.clone()),
                    protocols: i.protocols.clone().unwrap_or_default(),
                    listen_addrs: i.listen_addrs.clone().unwrap_or_default(),
                    observed_addr: sv(i.observed_addr.clone()),
                    transport: sv(i.transport.clone()),
                    security: sv(i.security.clone()),
                    muxer: sv(i.muxer.clone()),
                    direction: sv(i.direction.clone()),
                    remote_multiaddr: sv(i.remote_multiaddr.clone()),
                };
                let meta = self.meta_with(AD::Libp2pTraceIdentify(AdditionalLibP2pTraceIdentifyData {
                    metadata: tm,
                }));
                single(self.decorated(name, event, meta, D::Libp2pTraceIdentify(data)))
            }
            _ => Ok(Vec::new()),
        }
    }
}
