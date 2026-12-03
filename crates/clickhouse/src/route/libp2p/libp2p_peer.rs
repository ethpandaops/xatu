use super::enrichment::network_name;
use crate::route::generated::libp2p_peer::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[
        Name::Libp2pTraceConnected,
        Name::Libp2pTraceDisconnected,
        Name::Libp2pTraceAddPeer,
        Name::Libp2pTraceRemovePeer,
        Name::Libp2pTraceRecvRpc,
        Name::Libp2pTraceSendRpc,
        Name::Libp2pTraceDropRpc,
        Name::Libp2pTraceGraft,
        Name::Libp2pTracePrune,
    ])
}

fn upsert_peer_id(event: &DecoratedEvent) -> &str {
    let name = crate::router::event_name(event);
    match (name, event.data.as_ref()) {
        (Name::Libp2pTraceConnected, Some(Data::Libp2pTraceConnected(p))) => strv(p.remote_peer.as_ref()),
        (Name::Libp2pTraceDisconnected, Some(Data::Libp2pTraceDisconnected(p))) => {
            strv(p.remote_peer.as_ref())
        }
        (Name::Libp2pTraceAddPeer, Some(Data::Libp2pTraceAddPeer(p))) => strv(p.peer_id.as_ref()),
        (Name::Libp2pTraceRemovePeer, Some(Data::Libp2pTraceRemovePeer(p))) => strv(p.peer_id.as_ref()),
        (Name::Libp2pTraceRecvRpc, Some(Data::Libp2pTraceRecvRpc(p))) => strv(p.peer_id.as_ref()),
        (Name::Libp2pTraceSendRpc, Some(Data::Libp2pTraceSendRpc(p))) => strv(p.peer_id.as_ref()),
        (Name::Libp2pTraceDropRpc, Some(Data::Libp2pTraceDropRpc(p))) => strv(p.peer_id.as_ref()),
        (Name::Libp2pTraceGraft, Some(Data::Libp2pTraceGraft(p))) => strv(p.peer_id.as_ref()),
        (Name::Libp2pTracePrune, Some(Data::Libp2pTracePrune(p))) => strv(p.peer_id.as_ref()),
        _ => "",
    }
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let peer_id = upsert_peer_id(event);
        if peer_id.is_empty() {
            return Ok(());
        }
        self.unique_key
            .push(seahash64(&format!("{peer_id}{}", network_name(event))) as i64);
        self.updated_date_time.push(now_secs());
        self.peer_id.push(peer_id);
        self.append_metadata(event);
        self.rows += 1;
        Ok(())
    }
}
