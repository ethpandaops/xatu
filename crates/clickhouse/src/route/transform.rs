use pbjson_types::UInt64Value;
use ruint::aliases::U256;
use xatu_ethereum::client_version::split_semver;

use crate::route::convert::{parse_ipv6, parse_u64_strict, parse_u256, seahash_i64};

pub(crate) fn nonempty(s: &str) -> Option<&str> {
    (!s.is_empty()).then_some(s)
}

pub(crate) fn first_nonempty<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.is_empty() { b } else { a }
}

pub(crate) fn parse_u32_strict(s: &str) -> Option<u32> {
    parse_u64_strict(s).and_then(|v| u32::try_from(v).ok())
}

pub(crate) fn wrapped_u32s(values: &[UInt64Value]) -> Vec<u32> {
    values
        .iter()
        .filter_map(|v| u32::try_from(v.value).ok())
        .collect()
}

pub(crate) fn u256_list(values: &[String]) -> Result<Vec<U256>, String> {
    values.iter().map(|v| parse_u256(v)).collect()
}

pub(crate) fn peer_key(peer_id: &str, network: &str) -> i64 {
    seahash_i64(&format!("{peer_id}{network}"))
}

pub(crate) struct Topic<'a> {
    pub(crate) layer: &'a str,
    pub(crate) fork_digest_value: &'a str,
    pub(crate) name: &'a str,
    pub(crate) encoding: &'a str,
}

pub(crate) fn parse_topic(topic: &str) -> Topic<'_> {
    let parts: Vec<&str> = topic.split('/').collect();
    if topic.is_empty() || parts.len() != 5 {
        return Topic {
            layer: "",
            fork_digest_value: "",
            name: "",
            encoding: "",
        };
    }
    Topic {
        layer: parts[1],
        fork_digest_value: parts[2],
        name: parts[3],
        encoding: parts[4],
    }
}

pub(crate) fn depth_map(src: &std::collections::HashMap<u32, u64>) -> std::collections::BTreeMap<u8, u64> {
    src.iter()
        .filter(|(k, _)| **k <= 64)
        .map(|(k, v)| (*k as u8, *v))
        .collect()
}

pub(crate) fn u64_digits(s: &str) -> u64 {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse::<u64>().unwrap_or(u64::MAX)
    } else {
        0
    }
}

pub(crate) fn popcount(hex: &str) -> u32 {
    crate::route::convert::decode_hex(hex).map_or(0, |raw| raw.iter().map(|b| b.count_ones()).sum())
}

pub(crate) fn graffiti_text_strict(graffiti: &str) -> Result<String, String> {
    crate::route::convert::decode_graffiti(graffiti)
        .map(|(_, text)| text)
        .ok_or_else(|| format!("invalid Graffiti {graffiti:?}"))
}

#[derive(Debug, Default)]
pub(crate) struct Agent {
    pub(crate) implementation: String,
    pub(crate) version: String,
    pub(crate) version_major: String,
    pub(crate) version_minor: String,
    pub(crate) version_patch: String,
    pub(crate) platform: String,
}

pub(crate) fn parse_agent_version(raw: &str) -> Agent {
    if raw.is_empty() {
        return Agent::default();
    }
    let raw = raw.replacen("teku/teku", "teku", 1);
    let parts: Vec<&str> = raw.split('/').collect();
    let version = parts.get(1).copied().unwrap_or("");
    let release = version.strip_prefix('v').unwrap_or(version);
    let release = release.find(['-', '+', ' ']).map_or(release, |i| &release[..i]);
    let (major, minor, patch) = split_semver(release);
    Agent {
        implementation: parts[0].to_lowercase(),
        platform: parts.get(2).copied().unwrap_or("").to_string(),
        version: version.to_string(),
        version_major: major.to_string(),
        version_minor: minor.to_string(),
        version_patch: patch.split('.').next().unwrap_or("").to_string(),
    }
}

pub(crate) fn peer_key_or_zero(peer_id: &str, network: &str) -> i64 {
    if peer_id.is_empty() {
        0
    } else {
        peer_key(peer_id, network)
    }
}

pub(crate) fn rpc_root_key(root: &str) -> i64 {
    if root.is_empty() { 0 } else { seahash_i64(root) }
}

pub(crate) fn rpc_key(
    root: &str,
    suffix: &str,
    idx1: impl std::fmt::Display,
    idx2: impl std::fmt::Display,
) -> i64 {
    if root.is_empty() {
        return 0;
    }
    seahash_i64(&format!("{}_{suffix}_{idx1}_{idx2}", seahash_i64(root)))
}

pub(crate) fn seahash_or_zero(s: &str) -> i64 {
    if s.is_empty() { 0 } else { seahash_i64(s) }
}

pub(crate) fn nonzero_string(v: u64) -> String {
    if v == 0 { String::new() } else { v.to_string() }
}

pub(crate) fn sum_value(sum: &xatu_proto::xatu::telemetry::metrics::Sum) -> f64 {
    use xatu_proto::xatu::telemetry::metrics::sum::Value;
    match sum.value {
        Some(Value::AsInt(v)) => v as f64,
        Some(Value::AsDouble(v)) => v,
        None => 0.0,
    }
}

pub(crate) fn sum_value_int(sum: &xatu_proto::xatu::telemetry::metrics::Sum) -> Option<i64> {
    use xatu_proto::xatu::telemetry::metrics::sum::Value;

    match sum.value {
        Some(Value::AsInt(v)) => Some(v),
        _ => None,
    }
}

pub(crate) fn gauge_value(gauge: &xatu_proto::xatu::telemetry::metrics::Gauge) -> f64 {
    use xatu_proto::xatu::telemetry::metrics::gauge::Value;
    match gauge.value {
        Some(Value::AsInt(v)) => v as f64,
        Some(Value::AsDouble(v)) => v,
        None => 0.0,
    }
}

pub(crate) struct Multiaddr<'a> {
    pub(crate) protocol: &'a str,
    pub(crate) ip: Option<std::net::Ipv6Addr>,
    pub(crate) transport_protocol: &'a str,
    pub(crate) port: Option<u16>,
}

pub(crate) fn parse_multiaddr(addr: &str) -> Multiaddr<'_> {
    let parts: Vec<&str> = addr.split('/').collect();
    let (protocol, ip, transport_protocol, port) = match parts[..] {
        [_, protocol, ip, transport, port, ..] => {
            (protocol, ip, transport, parse_u64_strict(port).unwrap_or(0))
        }
        _ => ("", "", "", 0),
    };
    Multiaddr {
        protocol,
        ip: (!addr.is_empty()).then(|| parse_ipv6(ip)),
        transport_protocol,
        port: (port > 0).then_some(port as u16),
    }
}

pub(crate) fn conn_direction(direction: Option<u32>) -> &'static str {
    match direction {
        None => "",
        Some(1) => "inbound",
        Some(2) => "outbound",
        Some(_) => "unknown",
    }
}

#[derive(Default)]
pub(crate) struct Client<'a> {
    pub(crate) implementation: String,
    pub(crate) version: &'a str,
    pub(crate) version_major: &'a str,
    pub(crate) version_minor: &'a str,
    pub(crate) version_patch: &'a str,
}

pub(crate) fn parse_consensus_client(name: &str) -> Client<'_> {
    client(name, |parts, _| parts.len() > 2 && parts[0] == parts[1])
}

pub(crate) fn parse_execution_client(name: &str) -> Client<'_> {
    client(name, |parts, implementation| {
        implementation == "coregeth" && parts.len() > 2
    })
}

fn client(name: &str, skip_one: fn(&[&str], &str) -> bool) -> Client<'_> {
    let parts: Vec<&str> = name.splitn(4, '/').collect();
    if parts.len() <= 1 {
        return Client::default();
    }
    let implementation = parts[0].to_lowercase();
    let version = if skip_one(&parts, &implementation) {
        parts[2]
    } else {
        parts[1]
    };
    let (major, minor, patch) = split_semver(version.strip_prefix('v').unwrap_or(version));
    Client {
        implementation,
        version,
        version_major: major,
        version_minor: minor,
        version_patch: patch,
    }
}
