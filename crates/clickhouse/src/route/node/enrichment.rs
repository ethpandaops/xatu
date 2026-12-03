use xatu_proto::xatu::DecoratedEvent;
use xatu_proto::xatu::server_meta::{AdditionalData, Geo};

pub(super) fn consensus_geo(event: &DecoratedEvent) -> Option<&Geo> {
    match event.meta.as_ref()?.server.as_ref()?.additional_data.as_ref()? {
        AdditionalData::NodeRecordConsensus(a) => a.geo.as_ref(),
        _ => None,
    }
}

pub(super) fn execution_geo(event: &DecoratedEvent) -> Option<&Geo> {
    match event.meta.as_ref()?.server.as_ref()?.additional_data.as_ref()? {
        AdditionalData::NodeRecordExecution(a) => a.geo.as_ref(),
        _ => None,
    }
}

pub(super) fn parse_version(version: &str) -> (&str, &str, &str) {
    if version.is_empty() {
        return ("", "", "");
    }
    let mut parts = version.splitn(3, '.');
    let major = parts.next().unwrap_or("");
    let major = major.strip_prefix('v').unwrap_or(major);
    let minor = parts.next().unwrap_or("");
    let mut patch = parts.next().unwrap_or("");
    if let Some(i) = patch.find(['-', '+', ' ']) {
        patch = &patch[..i];
    }
    (major, minor, patch)
}

pub(super) fn ip_column(ip: &str) -> Option<std::net::Ipv6Addr> {
    (!ip.is_empty()).then(|| crate::route::convert::parse_ipv6(ip))
}

macro_rules! push_geo {
    ($batch:expr, $geo:expr) => {{
        let g = $geo;
        $batch.geo_city.push(g.map_or("", |g| g.city.as_str()));
        $batch.geo_country.push(g.map_or("", |g| g.country.as_str()));
        $batch
            .geo_country_code
            .push(g.map_or("", |g| g.country_code.as_str()));
        $batch
            .geo_continent_code
            .push(g.map_or("", |g| g.continent_code.as_str()));
        $batch.geo_longitude.push(Some(g.map_or(0.0, |g| g.longitude)));
        $batch.geo_latitude.push(Some(g.map_or(0.0, |g| g.latitude)));
        $batch
            .geo_autonomous_system_number
            .push(Some(g.map_or(0, |g| g.autonomous_system_number)));
        $batch
            .geo_autonomous_system_organization
            .push(Some(g.map_or("", |g| g.autonomous_system_organization.as_str())));
    }};
}

pub(super) use push_geo;
