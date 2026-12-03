use anyhow::{Result, anyhow};
use xatu_proto::xatu::libp2p::{
    ControlGraftMeta, ControlIDontWantMeta, ControlIHaveMeta, ControlIWantMeta, ControlMeta,
    ControlPruneMeta, DataColumnCustodyProbe, DeliverMessage, DuplicateMessage, Goodbye, Graft,
    HandleMetadata, HandleStatus, Join, Leave, MessageMeta, Metadata, PublishMessage, RejectMessage,
    RpcMeta as ProtoRpcMeta, Status, SubMeta,
};

use crate::{
    event::{CustodyProbe, Payload, RpcMeta, TraceEvent, TypedMap, TypedValue},
    processor::invalid,
    util::{boolv, f32v, i64v, sv, timestamp, u32v, u64v},
};

fn map<'a>(event: &'a TraceEvent, what: &str) -> Result<&'a TypedMap> {
    match &event.payload {
        Payload::Map(m) => Ok(m),
        _ => Err(invalid(what)),
    }
}

fn string<'a>(m: &'a TypedMap, key: &str) -> Option<&'a str> {
    match m.get(key) {
        Some(TypedValue::String(s)) => Some(s),
        _ => None,
    }
}

fn peer_id<'a>(m: &'a TypedMap, key: &str) -> Option<&'a str> {
    match m.get(key) {
        Some(TypedValue::PeerId(s)) => Some(s),
        _ => None,
    }
}

fn uint64(m: &TypedMap, key: &str) -> Option<u64> {
    match m.get(key) {
        Some(TypedValue::Uint64(v)) => Some(*v),
        _ => None,
    }
}

fn required<T>(v: Option<T>, msg: &str) -> Result<T> {
    v.ok_or_else(|| anyhow!("{msg}"))
}

pub(super) fn join(event: &TraceEvent) -> Result<Join> {
    let m = map(event, "Join")?;
    Ok(Join {
        topic: sv(required(string(m, "Topic"), "topic is required for Join")?),
    })
}

pub(super) fn leave(event: &TraceEvent) -> Result<Leave> {
    let m = map(event, "Leave")?;
    Ok(Leave {
        topic: sv(required(string(m, "Topic"), "topic is required for Leave")?),
    })
}

pub(super) fn graft(event: &TraceEvent) -> Result<Graft> {
    let m = map(event, "Graft")?;
    let peer = required(peer_id(m, "PeerID"), "peerID is required for Graft")?;
    let topic = required(string(m, "Topic"), "topic is required for Graft")?;
    Ok(Graft {
        topic: sv(topic),
        peer_id: sv(peer),
    })
}

pub(super) fn prune(event: &TraceEvent) -> Result<xatu_proto::xatu::libp2p::Prune> {
    let m = map(event, "Prune")?;
    let peer = required(peer_id(m, "PeerID"), "peerID is required for Prune")?;
    let topic = required(string(m, "Topic"), "topic is required for Prune")?;
    Ok(xatu_proto::xatu::libp2p::Prune {
        topic: sv(topic),
        peer_id: sv(peer),
    })
}

pub(super) fn publish_message(event: &TraceEvent) -> Result<PublishMessage> {
    let m = map(event, "PublishMessage")?;
    let msg_id = required(string(m, "MsgID"), "msgID is required for PublishMessage")?;
    let topic = required(string(m, "Topic"), "topic is required for PublishMessage")?;
    Ok(PublishMessage {
        msg_id: sv(msg_id),
        topic: sv(topic),
    })
}

struct MessageFields<'a> {
    msg_id: &'a str,
    topic: &'a str,
    peer_id: &'a str,
    reason: Option<&'a str>,
    local: bool,
    msg_size: i64,
    seq: u64,
}

fn message_fields<'a>(m: &'a TypedMap, what: &str, with_reason: bool) -> Result<MessageFields<'a>> {
    let msg_id = required(string(m, "MsgID"), &format!("msgID is required for {what}"))?;
    let topic = required(string(m, "Topic"), &format!("topic is required for {what}"))?;
    let peer_id = required(peer_id(m, "PeerID"), &format!("peerID is required for {what}"))?;
    let reason = if with_reason {
        Some(required(
            string(m, "Reason"),
            &format!("reason is required for {what}"),
        )?)
    } else {
        None
    };
    let local = match m.get("Local") {
        Some(TypedValue::Bool(b)) => *b,
        _ => return Err(anyhow!("local is required for {what}")),
    };
    let msg_size = match m.get("MsgSize") {
        Some(TypedValue::Int(v)) => *v,
        _ => return Err(anyhow!("msgSize is required for {what}")),
    };
    let seq_hex = required(string(m, "Seq"), &format!("seq is required for {what}"))?;
    let seq_bytes = hex::decode(seq_hex).map_err(|e| anyhow!("failed to decode Seq hex: {e}"))?;
    let seq = seq_bytes.iter().fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
    Ok(MessageFields {
        msg_id,
        topic,
        peer_id,
        reason,
        local,
        msg_size,
        seq,
    })
}

pub(super) fn reject_message(event: &TraceEvent) -> Result<RejectMessage> {
    let m = map(event, "RejectMessage")?;
    let f = message_fields(m, "RejectMessage", true)?;
    Ok(RejectMessage {
        msg_id: sv(f.msg_id),
        peer_id: sv(f.peer_id),
        topic: sv(f.topic),
        reason: sv(f.reason.unwrap_or_default()),
        local: boolv(f.local),
        msg_size: u32v(f.msg_size as u32),
        seq_number: u64v(f.seq),
    })
}

pub(super) fn duplicate_message(event: &TraceEvent) -> Result<DuplicateMessage> {
    let m = map(event, "DuplicateMessage")?;
    let f = message_fields(m, "DuplicateMessage", false)?;
    Ok(DuplicateMessage {
        msg_id: sv(f.msg_id),
        peer_id: sv(f.peer_id),
        topic: sv(f.topic),
        local: boolv(f.local),
        msg_size: u32v(f.msg_size as u32),
        seq_number: u64v(f.seq),
    })
}

pub(super) fn deliver_message(event: &TraceEvent) -> Result<DeliverMessage> {
    let m = map(event, "DeliverMessage")?;
    let f = message_fields(m, "DeliverMessage", false)?;
    Ok(DeliverMessage {
        msg_id: sv(f.msg_id),
        peer_id: sv(f.peer_id),
        topic: sv(f.topic),
        local: boolv(f.local),
        msg_size: u32v(f.msg_size as u32),
        seq_number: u64v(f.seq),
    })
}

pub(super) fn rpc_meta(event: &TraceEvent) -> Result<&RpcMeta> {
    match &event.payload {
        Payload::RpcMeta(meta) => Ok(meta),
        _ => Err(invalid("rpc")),
    }
}

fn strings(v: Option<&Vec<String>>) -> Vec<xatu_proto::pbjson_types::StringValue> {
    v.map_or_else(Vec::new, |v| {
        v.iter()
            .map(|s| xatu_proto::pbjson_types::StringValue { value: s.clone() })
            .collect()
    })
}

pub(super) fn proto_rpc_meta(meta: &RpcMeta) -> ProtoRpcMeta {
    ProtoRpcMeta {
        peer_id: sv(meta.peer_id.clone()),
        messages: meta
            .messages
            .iter()
            .flatten()
            .map(|m| MessageMeta {
                message_id: sv(m.msg_id.clone()),
                topic_id: sv(m.topic.clone()),
            })
            .collect(),
        subscriptions: meta
            .subscriptions
            .iter()
            .flatten()
            .map(|s| SubMeta {
                subscribe: boolv(s.subscribe),
                topic_id: sv(s.topic_id.clone()),
                requests_partial: s.requests_partial.and_then(boolv),
                supports_sending_partial: s.supports_sending_partial.and_then(boolv),
            })
            .collect(),
        control: meta.control.as_ref().map(|c| ControlMeta {
            ihave: c
                .ihave
                .iter()
                .flatten()
                .map(|i| ControlIHaveMeta {
                    topic_id: sv(i.topic_id.clone()),
                    message_ids: strings(i.msg_ids.as_ref()),
                })
                .collect(),
            iwant: c
                .iwant
                .iter()
                .flatten()
                .map(|i| ControlIWantMeta {
                    message_ids: strings(i.msg_ids.as_ref()),
                })
                .collect(),
            graft: c
                .graft
                .iter()
                .flatten()
                .map(|g| ControlGraftMeta {
                    topic_id: sv(g.topic_id.clone()),
                })
                .collect(),
            prune: c
                .prune
                .iter()
                .flatten()
                .map(|p| ControlPruneMeta {
                    topic_id: sv(p.topic_id.clone()),
                    peer_ids: strings(p.peer_ids.as_ref()),
                })
                .collect(),
            idontwant: c
                .idontwant
                .iter()
                .flatten()
                .map(|i| ControlIDontWantMeta {
                    message_ids: strings(i.msg_ids.as_ref()),
                })
                .collect(),
        }),
    }
}

pub(super) fn handle_metadata(event: &TraceEvent) -> Result<HandleMetadata> {
    let m = map(event, "HandleMetadata")?;
    let mut out = HandleMetadata::default();
    if let Some(p) = peer_id(m, "PeerID") {
        out.peer_id = sv(p);
    }
    if let Some(TypedValue::ProtocolId(p)) = m.get("ProtocolID") {
        out.protocol_id = sv(p.clone());
    }
    if let Some(TypedValue::Float64(l)) = m.get("LatencyS") {
        out.latency = f32v(*l as f32);
    }
    let mut metadata = Metadata::default();
    if let Some(v) = uint64(m, "SeqNumber") {
        metadata.seq_number = u64v(v);
    }
    if let Some(v) = string(m, "Attnets") {
        metadata.attnets = sv(v);
    }
    if let Some(v) = string(m, "Syncnets") {
        metadata.syncnets = sv(v);
    }
    if let Some(v) = string(m, "Error") {
        out.error = sv(v);
    }
    if let Some(v) = string(m, "Direction") {
        out.direction = sv(v);
    }
    if let Some(v) = uint64(m, "CustodyGroupCount") {
        metadata.custody_group_count = u64v(v);
    }
    out.metadata = Some(metadata);
    Ok(out)
}

pub(super) fn goodbye(event: &TraceEvent) -> Result<Goodbye> {
    let m = map(event, "Goodbye")?;
    let code = required(uint64(m, "Code"), "code is required for Goodbye")?;
    let mut out = Goodbye {
        remote_peer: sv(event.peer_id.clone()),
        code: u64v(code),
        ..Default::default()
    };
    if let Some(v) = string(m, "Reason") {
        out.reason = sv(v);
    }
    if let Some(v) = string(m, "Agent") {
        out.agent_version = sv(v);
    }
    Ok(out)
}

fn parse_status(m: &TypedMap) -> Status {
    let slot = |key: &str| match m.get(key) {
        Some(TypedValue::Slot(v)) => *v,
        _ => 0,
    };
    let epoch = match m.get("FinalizedEpoch") {
        Some(TypedValue::Epoch(v)) => *v,
        _ => 0,
    };
    Status {
        fork_digest: sv(string(m, "ForkDigest").unwrap_or_default()),
        finalized_root: sv(string(m, "FinalizedRoot").unwrap_or_default()),
        finalized_epoch: u64v(epoch),
        head_root: sv(string(m, "HeadRoot").unwrap_or_default()),
        head_slot: u64v(slot("HeadSlot")),
        earliest_available_slot: u64v(slot("EarliestAvailableSlot")),
    }
}

pub(super) fn handle_status(event: &TraceEvent) -> Result<HandleStatus> {
    let m = map(event, "HandleStatus")?;
    let mut out = HandleStatus::default();
    if let Some(p) = peer_id(m, "PeerID") {
        out.peer_id = sv(p);
    }
    if let Some(TypedValue::ProtocolId(p)) = m.get("ProtocolID") {
        out.protocol_id = sv(p.clone());
    }
    if let Some(TypedValue::Float64(l)) = m.get("LatencyS") {
        out.latency = f32v(*l as f32);
    }
    if let Some(v) = string(m, "Direction") {
        out.direction = sv(v);
    }
    if let Some(TypedValue::Map(req)) = m.get("Request") {
        out.request = Some(parse_status(req));
    }
    if let Some(TypedValue::Map(resp)) = m.get("Response") {
        out.response = Some(parse_status(resp));
    }
    if let Some(v) = string(m, "Error") {
        out.error = sv(v);
    }
    Ok(out)
}

pub(super) fn custody_probe(event: &TraceEvent) -> Result<DataColumnCustodyProbe> {
    match &event.payload {
        Payload::CustodyProbe(p) => Ok(typed_custody_probe(p)),
        Payload::Map(m) => Ok(map_custody_probe(m)),
        _ => Err(anyhow!(
            "invalid payload type for CustodyProbe: expected *TraceEventCustodyProbe or map[string]any"
        )),
    }
}

fn typed_custody_probe(p: &CustodyProbe) -> DataColumnCustodyProbe {
    DataColumnCustodyProbe {
        peer_id: p.peer_id.clone().and_then(sv),
        slot: u32v(p.slot as u32),
        epoch: u32v(p.epoch as u32),
        column_index: u32v(p.column_id as u32),
        result: sv(p.result.clone()),
        response_time_ms: i64v(p.duration / 1_000_000),
        beacon_block_root: sv(p.block_hash.clone()),
        column_rows_count: u32v(p.column_size as u32),
        error: if p.error.is_empty() {
            None
        } else {
            sv(p.error.clone())
        },
        ..Default::default()
    }
}

fn map_custody_probe(m: &TypedMap) -> DataColumnCustodyProbe {
    let mut probe = DataColumnCustodyProbe::default();
    if let Some(TypedValue::Time(t)) = m.get("JobStartTimestamp") {
        probe.job_start_timestamp = Some(timestamp(*t));
    }
    if let Some(v) = string(m, "PeerID") {
        probe.peer_id = sv(v);
    }
    if let Some(v) = uint64(m, "Slot") {
        probe.slot = u32v(v as u32);
    }
    if let Some(v) = uint64(m, "Epoch") {
        probe.epoch = u32v(v as u32);
    }
    if let Some(v) = uint64(m, "ColumnIndex") {
        probe.column_index = u32v(v as u32);
    }
    if let Some(v) = string(m, "Result") {
        probe.result = sv(v);
    }
    if let Some(TypedValue::Int64(v)) = m.get("DurationMs") {
        probe.response_time_ms = i64v(*v);
    }
    if let Some(v) = string(m, "Error") {
        probe.error = sv(v);
    }
    if let Some(v) = string(m, "BlockHash") {
        probe.beacon_block_root = sv(v);
    }
    if let Some(TypedValue::Int(v)) = m.get("ColumnSize") {
        probe.column_rows_count = u32v(*v as u32);
    }
    probe
}

pub(super) fn parse_execution_client_version(v: &str) -> (String, String, String, String, String) {
    if v.is_empty() {
        return Default::default();
    }
    let parts: Vec<&str> = v.split('/').filter(|p| !p.is_empty()).collect();
    let Some(implementation) = parts.first() else {
        return (
            v.to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
    };
    let Some(version) = parts.get(1) else {
        return (
            (*implementation).to_string(),
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
    };
    let version = version.strip_prefix('v').unwrap_or(version);
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let nums: Vec<&str> = core.split('.').filter(|p| !p.is_empty()).collect();
    let get = |i: usize| nums.get(i).map_or_else(String::new, |s| (*s).to_string());
    (
        (*implementation).to_string(),
        version.to_string(),
        get(0),
        get(1),
        get(2),
    )
}

#[cfg(test)]
mod tests {
    use super::parse_execution_client_version;

    #[test]
    fn parses_execution_client_versions() {
        assert_eq!(
            parse_execution_client_version("Geth/v1.16.4-stable-41714b49/linux-amd64/go1.24.7"),
            (
                "Geth".into(),
                "1.16.4-stable-41714b49".into(),
                "1".into(),
                "16".into(),
                "4".into()
            )
        );
        assert_eq!(
            parse_execution_client_version("Nethermind/v1.32.4+1c4c7c0a/linux-x64"),
            (
                "Nethermind".into(),
                "1.32.4+1c4c7c0a".into(),
                "1".into(),
                "32".into(),
                "4".into()
            )
        );
        assert_eq!(parse_execution_client_version("reth").0, "reth");
    }
}
