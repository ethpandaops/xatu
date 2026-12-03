use xatu_proto::xatu::DecoratedEvent;
use xatu_proto::xatu::libp2p::TraceEventMetadata;

pub(super) use crate::route::prelude::network_name;
pub(super) use crate::route::transform::{parse_agent_version, peer_key};

pub(super) fn parse_multiaddr(addr: &str) -> (&str, &str, &str, u64) {
    let parts: Vec<&str> = addr.split('/').collect();
    if parts.len() < 5 {
        return ("", "", "", 0);
    }
    let port = crate::route::convert::parse_u64_strict(parts[4]).unwrap_or(0);
    (parts[1], parts[2], parts[3], port)
}

pub(super) fn trace_peer_id(meta: Option<&TraceEventMetadata>) -> &str {
    meta.and_then(|m| m.peer_id.as_ref())
        .map_or("", |p| p.value.as_str())
}

macro_rules! push_agent {
    ($batch:expr, $raw:expr) => {{
        let a = $crate::route::libp2p::enrichment::parse_agent_version($raw);
        $batch.remote_agent_implementation.push(a.implementation);
        $batch.remote_agent_version.push(a.version);
        $batch.remote_agent_version_major.push(a.version_major);
        $batch.remote_agent_version_minor.push(a.version_minor);
        $batch.remote_agent_version_patch.push(a.version_patch);
        $batch.remote_agent_platform.push(a.platform);
    }};
}

pub(super) use push_agent;

pub(super) fn server_peer_geo(event: &DecoratedEvent) -> Option<&xatu_proto::xatu::server_meta::Geo> {
    use xatu_proto::xatu::server_meta::AdditionalData as S;
    let peer = match event.meta.as_ref()?.server.as_ref()?.additional_data.as_ref()? {
        S::Libp2pTraceConnected(a) => a.peer.as_ref(),
        S::Libp2pTraceDisconnected(a) => a.peer.as_ref(),
        S::Libp2pTraceIdentify(a) => a.peer.as_ref(),
        S::Libp2pTraceSyntheticHeartbeat(a) => a.peer.as_ref(),
        _ => None,
    };
    peer?.geo.as_ref()
}

macro_rules! push_remote_geo {
    ($batch:expr, $geo:expr) => {{
        match $geo {
            Some(g) => {
                $batch.remote_geo_city.push(g.city.as_str());
                $batch.remote_geo_country.push(g.country.as_str());
                $batch.remote_geo_country_code.push(g.country_code.as_str());
                $batch.remote_geo_continent_code.push(g.continent_code.as_str());
                $batch.remote_geo_longitude.push(Some(g.longitude as f64));
                $batch.remote_geo_latitude.push(Some(g.latitude as f64));
                $batch
                    .remote_geo_autonomous_system_number
                    .push(Some(g.autonomous_system_number));
                $batch
                    .remote_geo_autonomous_system_organization
                    .push(Some(g.autonomous_system_organization.as_str()));
            }
            None => {
                $batch.remote_geo_city.push("");
                $batch.remote_geo_country.push("");
                $batch.remote_geo_country_code.push("");
                $batch.remote_geo_continent_code.push("");
                $batch.remote_geo_longitude.push_null();
                $batch.remote_geo_latitude.push_null();
                $batch.remote_geo_autonomous_system_number.push_null();
                $batch.remote_geo_autonomous_system_organization.push_null();
            }
        }
    }};
}

pub(super) use push_remote_geo;
