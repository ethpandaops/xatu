use super::enrichment::{
    network_name, parse_multiaddr, peer_key, push_agent, push_remote_geo, server_peer_geo,
};
use crate::route::generated::libp2p_disconnected::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::Libp2pTraceDisconnected])
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(p) = payload!(event, Libp2pTraceDisconnected) else {
            return Err(invalid("nil libp2p_trace_disconnected payload"));
        };
        if p.remote_peer.is_none() {
            return Err(invalid("nil RemotePeer"));
        }
        runtime!(self, event);
        self.append_metadata(event);
        let remote_peer = strv(p.remote_peer.as_ref());
        self.direction.push(strv(p.direction.as_ref()));
        self.opened.push(p.opened.as_ref());
        #[expect(deprecated, reason = "the event still carries the deprecated transient flag")]
        self.transient.push(boolv(p.transient.as_ref()));
        let maddrs = strv(p.remote_maddrs.as_ref());
        if maddrs.is_empty() {
            self.remote_protocol.push("");
            self.remote_ip.push_null();
            self.remote_transport_protocol.push("");
            self.remote_port.push_null();
        } else {
            let (protocol, ip, transport, port) = parse_multiaddr(maddrs);
            self.remote_protocol.push(protocol);
            self.remote_ip.push(Some(parse_ipv6(ip)));
            self.remote_transport_protocol.push(transport);
            self.remote_port.push((port > 0).then_some(port as u16));
        }
        push_agent!(self, strv(p.agent_version.as_ref()));
        self.remote_peer_id_unique_key.push(if remote_peer.is_empty() {
            0
        } else {
            peer_key(remote_peer, network_name(event))
        });
        push_remote_geo!(
            self,
            match event
                .meta
                .as_ref()
                .and_then(|m| m.server.as_ref())
                .and_then(|s| s.additional_data.as_ref())
            {
                Some(xatu_proto::xatu::server_meta::AdditionalData::Libp2pTraceDisconnected(_)) =>
                    server_peer_geo(event),
                _ => None,
            }
        );
        self.rows += 1;
        Ok(())
    }
}
