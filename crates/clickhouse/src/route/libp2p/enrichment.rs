use xatu_proto::xatu::libp2p::TraceEventMetadata;

pub(super) use crate::route::prelude::network_name;
pub(super) use crate::route::transform::peer_key;

pub(super) fn trace_peer_id(meta: Option<&TraceEventMetadata>) -> &str {
    meta.and_then(|m| m.peer_id.as_ref())
        .map_or("", |p| p.value.as_str())
}
