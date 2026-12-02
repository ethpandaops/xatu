use super::enrichment::{
    network_name, parse_multiaddr, peer_key, push_agent, push_remote_geo, server_peer_geo,
};
use crate::route::generated::libp2p_synthetic_heartbeat::Batch;
use crate::route::prelude::*;

pub(crate) fn route() -> Box<dyn Route> {
    StaticRoute::<Batch>::boxed(&[Name::Libp2pTraceSyntheticHeartbeat])
}

impl Flatten for Batch {
    fn flatten_to(&mut self, event: &DecoratedEvent) -> Result<(), FlattenError> {
        if event.event.is_none() {
            return Ok(());
        }
        let Some(p) = payload!(event, Libp2pTraceSyntheticHeartbeat) else {
            return Err(invalid("nil libp2p_trace_synthetic_heartbeat payload"));
        };
        runtime!(self, event);
        self.append_metadata(event);
        let maddrs = strv(p.remote_maddrs.as_ref());
        if maddrs.is_empty() {
            self.remote_maddrs.push("");
            self.remote_ip.push_null();
            self.remote_port.push_null();
        } else {
            self.remote_maddrs.push(maddrs);
            let (_, ip, _, port) = parse_multiaddr(maddrs);
            self.remote_ip.push(Some(parse_ipv6(ip)));
            self.remote_port.push((port > 0).then_some(port as u16));
        }
        self.latency_ms.push(p.latency_ms.as_ref().map(|v| v.value));
        self.direction.push(match p.direction.as_ref().map(|d| d.value) {
            None => "",
            Some(1) => "inbound",
            Some(2) => "outbound",
            Some(_) => "unknown",
        });
        self.protocols.push(&p.protocols);
        self.connection_age_ms
            .push(p.connection_age_ns.as_ref().map(|v| v.value / 1_000_000));
        push_agent!(self, strv(p.agent_version.as_ref()));
        let remote = strv(p.remote_peer.as_ref());
        self.remote_peer_id_unique_key.push(if remote.is_empty() {
            0
        } else {
            peer_key(remote, network_name(event))
        });
        push_remote_geo!(
            self,
            match event
                .meta
                .as_ref()
                .and_then(|m| m.server.as_ref())
                .and_then(|s| s.additional_data.as_ref())
            {
                Some(xatu_proto::xatu::server_meta::AdditionalData::Libp2pTraceSyntheticHeartbeat(_)) =>
                    server_peer_geo(event),
                _ => None,
            }
        );
        self.rows += 1;
        Ok(())
    }
}
