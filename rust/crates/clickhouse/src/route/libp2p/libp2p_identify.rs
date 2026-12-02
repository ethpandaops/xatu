use super::enrichment::{
    network_name, parse_multiaddr, peer_key, push_agent, push_remote_geo, server_peer_geo, trace_peer_id,
};
use crate::route::generated::libp2p_identify::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::Libp2pTraceIdentify])
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(p) = payload!(event, Libp2pTraceIdentify) else {
            return Err(invalid("nil libp2p_trace_identify payload"));
        };
        runtime!(self, event);
        self.append_metadata(event);
        self.success.push(boolv(p.success.as_ref()));
        let err = strv(p.error.as_ref());
        self.error.push((!err.is_empty()).then_some(err));
        let maddr = strv(p.remote_multiaddr.as_ref());
        self.remote_multiaddr.push(maddr);
        if maddr.is_empty() {
            self.remote_protocol.push("");
            self.remote_ip.push_null();
            self.remote_transport_protocol.push("");
            self.remote_port.push(0);
        } else {
            let (protocol, ip, transport, port) = parse_multiaddr(maddr);
            self.remote_protocol.push(protocol);
            self.remote_ip.push(Some(parse_ipv6(ip)));
            self.remote_transport_protocol.push(transport);
            self.remote_port.push(if port > 0 { port as u16 } else { 0 });
        }
        push_agent!(self, strv(p.agent_version.as_ref()));
        self.protocol_version.push(strv(p.protocol_version.as_ref()));
        self.protocols.push(&p.protocols);
        self.listen_addrs.push(&p.listen_addrs);
        self.observed_addr.push(strv(p.observed_addr.as_ref()));
        self.transport.push(strv(p.transport.as_ref()));
        self.security.push(strv(p.security.as_ref()));
        self.muxer.push(strv(p.muxer.as_ref()));
        self.direction.push(strv(p.direction.as_ref()));
        let mut remote_peer = strv(p.remote_peer.as_ref());
        if remote_peer.is_empty() {
            remote_peer =
                trace_peer_id(additional_data!(event, Libp2pTraceIdentify).and_then(|a| a.metadata.as_ref()));
        }
        self.remote_peer_id_unique_key
            .push(peer_key(remote_peer, network_name(event)));
        push_remote_geo!(
            self,
            match event
                .meta
                .as_ref()
                .and_then(|m| m.server.as_ref())
                .and_then(|s| s.additional_data.as_ref())
            {
                Some(xatu_proto::xatu::server_meta::AdditionalData::Libp2pTraceIdentify(_)) =>
                    server_peer_geo(event),
                _ => None,
            }
        );
        self.rows += 1;
        Ok(())
    }
}
