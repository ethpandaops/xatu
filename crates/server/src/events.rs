use std::time::Duration;

use pbjson_types::{BoolValue, StringValue, UInt32Value};
use xatu_proto::xatu::{
    DecoratedEvent, Event, ServerMeta,
    client_meta::AdditionalData as ClientData,
    decorated_event::Data,
    eth::v2::{event_block, event_block_v2},
    event,
    server_meta::{
        AdditionalBeaconP2pAttestationData, AdditionalData as ServerData,
        AdditionalLibP2pTraceSyntheticHeartbeatData, AdditionalLibp2PTraceConnectedData,
        AdditionalLibp2PTraceDisconnectedData, AdditionalLibp2PTraceIdentifyData,
        AdditionalNodeRecordConsensusData, AdditionalNodeRecordExecutionData, Peer,
    },
};

use crate::{
    geoip::{self, Provider},
    store::Cache,
};

/// Why an event was rejected; either aborts the whole request.
#[derive(Debug)]
pub enum RouteError {
    Unknown(String),
    Invalid(String, &'static str),
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(n) => write!(
                f,
                "failed to create event for {n} event handler: event type {n} is unknown "
            ),
            Self::Invalid(n, why) => write!(f, "{n} event failed validation: {why}"),
        }
    }
}

/// The event's proto enum name, or its number when the name is unknown.
pub fn event_name(ev: &Event) -> std::borrow::Cow<'static, str> {
    event::Name::try_from(ev.name).map_or_else(|_| ev.name.to_string().into(), |n| n.as_str_name().into())
}

const UNROUTED: [&str; 16] = [
    "EXECUTION_CANONICAL_BLOCK",
    "EXECUTION_CANONICAL_TRANSACTION",
    "EXECUTION_CANONICAL_LOGS",
    "EXECUTION_CANONICAL_TRACES",
    "EXECUTION_CANONICAL_NATIVE_TRANSFERS",
    "EXECUTION_CANONICAL_ERC20_TRANSFERS",
    "EXECUTION_CANONICAL_ERC721_TRANSFERS",
    "EXECUTION_CANONICAL_CONTRACTS",
    "EXECUTION_CANONICAL_BALANCE_DIFFS",
    "EXECUTION_CANONICAL_STORAGE_DIFFS",
    "EXECUTION_CANONICAL_NONCE_DIFFS",
    "EXECUTION_CANONICAL_BALANCE_READS",
    "EXECUTION_CANONICAL_STORAGE_READS",
    "EXECUTION_CANONICAL_NONCE_READS",
    "EXECUTION_CANONICAL_FOUR_BYTE_COUNTS",
    "EXECUTION_CANONICAL_ADDRESS_APPEARANCES",
];

fn data_matches(name: &str, data: Option<&Data>) -> Option<bool> {
    if UNROUTED.contains(&name) || !Data::JSON_NAMES.contains(&name) {
        return None;
    }
    Some(data.is_some_and(|d| d.json_name() == name))
}

fn sv(v: Option<&StringValue>) -> &str {
    v.map_or("", |s| s.value.as_str())
}

trait StateRoot {
    fn root(&self) -> &str;
}

impl StateRoot for String {
    fn root(&self) -> &str {
        self
    }
}

impl StateRoot for Option<StringValue> {
    fn root(&self) -> &str {
        sv(self.as_ref())
    }
}

#[allow(deprecated, reason = "deprecated event payloads are still ingested")]
pub fn validate(name: &str, ev: &DecoratedEvent) -> Result<(), RouteError> {
    let data = ev.data.as_ref();
    match data_matches(name, data) {
        None => return Err(RouteError::Unknown(name.to_string())),
        Some(false) => return Err(RouteError::Invalid(name.to_string(), "failed to cast event data")),
        Some(true) => {}
    }
    let invalid = |why| Err(RouteError::Invalid(name.to_string(), why));
    match data {
        Some(Data::EthV1BeaconStateRandao(d)) if d.randao.is_empty() => invalid("randao is empty"),
        Some(Data::EthV1ForkChoiceReorg(d)) if d.before.is_none() && d.after.is_none() => {
            invalid("both before and after fork choice snapshots are nil")
        }
        Some(Data::EthV1ForkChoiceReorgV2(d)) if d.before.is_none() && d.after.is_none() => {
            invalid("both before and after fork choice snapshots are nil")
        }
        Some(Data::EthV1Validators(d)) if d.validators.is_empty() => invalid("no validators found"),
        Some(Data::Libp2pTraceRpcDataColumnCustodyProbe(d)) if sv(d.peer_id.as_ref()).is_empty() => {
            invalid("peer_id is required")
        }
        Some(Data::Libp2pTraceSyntheticHeartbeat(d)) if d.remote_peer.is_none() => {
            invalid("remote peer is nil")
        }
        Some(Data::Libp2pTraceIdentify(d)) if d.remote_peer.is_none() => invalid("remote peer is nil"),
        Some(Data::MevRelayValidatorRegistration(d))
            if d.message
                .as_ref()
                .and_then(|m| m.pubkey.as_ref())
                .is_some_and(|p| p.value.is_empty()) =>
        {
            invalid("validator pubkey is empty")
        }
        _ => Ok(()),
    }
}

fn client_data(ev: &DecoratedEvent) -> Option<&ClientData> {
    ev.meta.as_ref()?.client.as_ref()?.additional_data.as_ref()
}

fn v1_state_root<'a>(version: &str, msg: Option<&'a event_block::Message>) -> Option<&'a str> {
    use event_block::Message as M;
    Some(match (version, msg?) {
        ("phase0", M::Phase0Block(b)) => b.state_root.root(),
        ("altair", M::AltairBlock(b)) => b.state_root.root(),
        ("bellatrix", M::BellatrixBlock(b)) => b.state_root.root(),
        ("capella", M::CapellaBlock(b)) => b.state_root.root(),
        ("deneb", M::DenebBlock(b)) => b.state_root.root(),
        ("electra", M::ElectraBlock(b)) => b.state_root.root(),
        ("fulu", M::FuluBlock(b)) => b.state_root.root(),
        ("gloas", M::GloasBlock(b)) => b.state_root.root(),
        _ => return None,
    })
}

fn v2_state_root<'a>(version: &str, msg: Option<&'a event_block_v2::Message>) -> Option<&'a str> {
    use event_block_v2::Message as M;
    Some(match (version, msg?) {
        ("phase0", M::Phase0Block(b)) => b.state_root.root(),
        ("altair", M::AltairBlock(b)) => b.state_root.root(),
        ("bellatrix", M::BellatrixBlock(b)) => b.state_root.root(),
        ("capella", M::CapellaBlock(b)) => b.state_root.root(),
        ("deneb", M::DenebBlock(b)) => b.state_root.root(),
        ("electra", M::ElectraBlock(b)) => b.state_root.root(),
        ("fulu", M::FuluBlock(b)) => b.state_root.root(),
        ("gloas", M::GloasBlock(b)) => b.state_root.root(),
        _ => return None,
    })
}

const BLOCK_TTL: Duration = Duration::from_mins(30);

async fn seen_before(cache: &Cache, hash: &str, version: &str) -> bool {
    match cache
        .get_or_set(&format!("beacon_block:{hash}"), version, BLOCK_TTL)
        .await
    {
        Ok((_, retrieved)) => retrieved,
        Err(e) => {
            tracing::error!(error = %e, "failed to retrieve from cache");
            true
        }
    }
}

/// Returns true when the event must be dropped (duplicate or malformed blocks).
#[allow(deprecated, reason = "deprecated event payloads are still ingested")]
pub async fn filter(ev: &DecoratedEvent, cache: &Cache) -> bool {
    match (ev.data.as_ref(), client_data(ev)) {
        (Some(Data::EthV2BeaconBlock(d)), Some(ClientData::EthV2BeaconBlock(a))) => {
            let version = a.version.as_str();
            match v1_state_root(version, d.message.as_ref()) {
                Some(hash) if !hash.is_empty() => seen_before(cache, hash, version).await,
                _ => true,
            }
        }
        (Some(Data::EthV2BeaconBlockV2(d)), Some(ClientData::EthV2BeaconBlockV2(a))) => {
            let version = a.version.as_str();
            match v2_state_root(version, d.message.as_ref()) {
                Some(hash) if !hash.is_empty() => {
                    !a.finalized_when_requested && seen_before(cache, hash, version).await
                }
                _ => true,
            }
        }
        (Some(Data::EthV3ValidatorBlock(d)), Some(ClientData::EthV3ValidatorBlock(a))) => {
            v2_state_root(&a.version, d.message.as_ref()).is_none_or(str::is_empty)
        }
        (Some(Data::EthV2BeaconBlock(_) | Data::EthV2BeaconBlockV2(_) | Data::EthV3ValidatorBlock(_)), _) => {
            true
        }
        _ => false,
    }
}

fn multiaddr_ip(maddr: &str) -> Option<&str> {
    if maddr.is_empty() {
        return None;
    }
    let parts: Vec<&str> = maddr.split('/').collect();
    parts.get(2).copied().filter(|s| !s.is_empty())
}

fn peer_geo(geo: Option<&Provider>, ip: Option<&str>) -> Option<Peer> {
    let ip = ip?;
    geoip::parse_ip(ip)?;
    Some(Peer {
        geo: Some(geo?.lookup_geo(ip)?),
    })
}

fn node_record_geo(geo: Option<&Provider>, ip: &str) -> Option<xatu_proto::xatu::server_meta::Geo> {
    let parsed = geoip::parse_ip(ip)?;
    let r = geo?.lookup_ip(parsed, geoip::Precision::Full);
    match r {
        Ok(r) => Some(r.to_geo(true)),
        Err(e) => {
            tracing::warn!(ip = %ip, error = %e, "failed to lookup geoip data");
            None
        }
    }
}

struct Endpoint {
    ip: Option<String>,
    tcp: Option<u32>,
    udp: Option<u32>,
    quic: Option<u32>,
    has_ipv6: bool,
}

fn enr_endpoint(enr: &str) -> Option<(crate::enr::ParsedEnr, Endpoint)> {
    if enr.is_empty() {
        return None;
    }
    let p = match crate::enr::parse(enr) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = %e, enr = %enr, "failed to parse ENR");
            return None;
        }
    };
    let ep = if p.ip4.is_some() {
        Endpoint {
            ip: p.ip4.clone(),
            tcp: p.tcp4,
            udp: p.udp4,
            quic: p.quic4,
            has_ipv6: p.ip6.is_some(),
        }
    } else if p.ip6.is_some() {
        Endpoint {
            ip: p.ip6.clone(),
            tcp: p.tcp6,
            udp: p.udp6,
            quic: p.quic6,
            has_ipv6: true,
        }
    } else {
        Endpoint {
            ip: None,
            tcp: None,
            udp: None,
            quic: None,
            has_ipv6: false,
        }
    };
    Some((p, ep))
}

fn wrap_u32(v: Option<u32>) -> Option<UInt32Value> {
    v.map(|value| UInt32Value { value })
}

/// Adds server-side enrichment (peer geo, ENR endpoints) to the server meta and event data.
pub fn append_server_meta(ev: &mut DecoratedEvent, meta: &mut ServerMeta, geo: Option<&Provider>) {
    let additional = match ev.data.as_mut() {
        Some(Data::BeaconP2pAttestation(_)) => {
            let ip = if let Some(ClientData::BeaconP2pAttestation(a)) = client_data(ev) {
                a.peer.as_ref().map(|p| p.ip.clone())
            } else {
                tracing::error!("failed to cast client additional data");
                None
            };
            peer_geo(geo, ip.as_deref().filter(|s| !s.is_empty())).map(|peer| {
                ServerData::BeaconP2pAttestation(AdditionalBeaconP2pAttestationData { peer: Some(peer) })
            })
        }
        Some(Data::Libp2pTraceConnected(d)) => {
            peer_geo(geo, multiaddr_ip(sv(d.remote_maddrs.as_ref()))).map(|peer| {
                ServerData::Libp2pTraceConnected(AdditionalLibp2PTraceConnectedData { peer: Some(peer) })
            })
        }
        Some(Data::Libp2pTraceDisconnected(d)) => peer_geo(geo, multiaddr_ip(sv(d.remote_maddrs.as_ref())))
            .map(|peer| {
                ServerData::Libp2pTraceDisconnected(AdditionalLibp2PTraceDisconnectedData {
                    peer: Some(peer),
                })
            }),
        Some(Data::Libp2pTraceSyntheticHeartbeat(d)) => {
            peer_geo(geo, multiaddr_ip(sv(d.remote_maddrs.as_ref()))).map(|peer| {
                ServerData::Libp2pTraceSyntheticHeartbeat(AdditionalLibP2pTraceSyntheticHeartbeatData {
                    peer: Some(peer),
                })
            })
        }
        Some(Data::Libp2pTraceIdentify(d)) => peer_geo(geo, multiaddr_ip(sv(d.remote_multiaddr.as_ref())))
            .map(|peer| {
                ServerData::Libp2pTraceIdentify(AdditionalLibp2PTraceIdentifyData { peer: Some(peer) })
            }),
        Some(Data::NodeRecordConsensus(d)) => {
            let Some((_, ep)) = enr_endpoint(sv(d.enr.as_ref())) else {
                return;
            };
            if let Some(ip) = ep.ip {
                d.ip = Some(StringValue { value: ip });
                if ep.tcp.is_some() {
                    d.tcp = wrap_u32(ep.tcp);
                }
                if ep.udp.is_some() {
                    d.udp = wrap_u32(ep.udp);
                }
                if ep.quic.is_some() {
                    d.quic = wrap_u32(ep.quic);
                }
            }
            let Some(ip) = d.ip.as_ref().map(|v| v.value.clone()) else {
                return;
            };
            if ep.has_ipv6 {
                d.has_ipv6 = Some(BoolValue { value: true });
            }
            node_record_geo(geo, &ip)
                .map(|g| ServerData::NodeRecordConsensus(AdditionalNodeRecordConsensusData { geo: Some(g) }))
        }
        Some(Data::NodeRecordExecution(d)) => {
            let Some((parsed, ep)) = enr_endpoint(sv(d.enr.as_ref())) else {
                return;
            };
            d.node_id = Some(StringValue {
                value: parsed.node_id,
            });
            if let Some(ip) = ep.ip {
                d.ip = Some(StringValue { value: ip });
                if ep.tcp.is_some() {
                    d.tcp = wrap_u32(ep.tcp);
                }
                if ep.udp.is_some() {
                    d.udp = wrap_u32(ep.udp);
                }
            }
            let Some(ip) = d.ip.as_ref().map(|v| v.value.clone()) else {
                return;
            };
            if ep.has_ipv6 {
                d.has_ipv6 = Some(BoolValue { value: true });
            }
            node_record_geo(geo, &ip)
                .map(|g| ServerData::NodeRecordExecution(AdditionalNodeRecordExecutionData { geo: Some(g) }))
        }
        _ => None,
    };
    if additional.is_some() {
        meta.additional_data = additional;
    }
}

#[cfg(test)]
mod tests {
    use xatu_proto::xatu::{Event, decorated_event::Data, eth::v1::EventHeadV2};

    use super::*;

    #[test]
    fn known_names_validate_their_payload_type() {
        let ev = DecoratedEvent {
            event: Some(Event::default()),
            data: Some(Data::EthV1EventsHeadV2(EventHeadV2::default())),
            ..Default::default()
        };
        assert!(validate("BEACON_API_ETH_V1_EVENTS_HEAD_V2", &ev).is_ok());
        assert!(matches!(
            validate("BEACON_API_ETH_V1_EVENTS_BLOCK_V2", &ev),
            Err(RouteError::Invalid(..))
        ));
        assert!(matches!(
            validate("BEACON_API_ETH_V1_EVENTS_UNKNOWN", &ev),
            Err(RouteError::Unknown(_))
        ));
    }

    #[test]
    fn execution_canonical_data_is_unknown() {
        for name in UNROUTED {
            assert!(Data::JSON_NAMES.contains(&name), "{name}");
            assert!(matches!(
                validate(name, &DecoratedEvent::default()),
                Err(RouteError::Unknown(_))
            ));
        }
    }

    #[test]
    fn multiaddr_ip_takes_third_segment() {
        assert_eq!(multiaddr_ip("/ip4/1.2.3.4/tcp/9000"), Some("1.2.3.4"));
        assert_eq!(multiaddr_ip("/ip4"), None);
    }
}
