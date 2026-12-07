use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use alloy_rlp::Bytes;
use anyhow::{Result, anyhow};
use enr::{Enr, k256::ecdsa::SigningKey};

/// The fields of a node record, as stored by the coordinator.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParsedEnr {
    pub enr: String,
    pub signature: Vec<u8>,
    pub seq: u64,
    pub id: Option<String>,
    pub node_id: String,
    pub peer_id: Option<String>,
    pub secp256k1: Option<Vec<u8>>,
    pub ip4: Option<String>,
    pub ip6: Option<String>,
    pub tcp4: Option<u32>,
    pub tcp6: Option<u32>,
    pub udp4: Option<u32>,
    pub udp6: Option<u32>,
    pub quic4: Option<u32>,
    pub quic6: Option<u32>,
    pub eth2: Option<Vec<u8>>,
    pub attnets: Option<Vec<u8>>,
    pub syncnets: Option<Vec<u8>>,
    pub cgc: Option<Vec<u8>>,
    pub nfd: Option<Vec<u8>>,
}

fn raw_bytes(enr: &Enr<SigningKey>, key: &str) -> Option<Vec<u8>> {
    enr.get_decodable::<Bytes>(key)?.ok().map(Vec::from)
}

fn nonzero(p: Option<u16>) -> Option<u32> {
    p.filter(|p| *p != 0).map(u32::from)
}

fn locality_score(ip: IpAddr) -> u8 {
    let private = match ip {
        IpAddr::V4(v4) => v4.is_private(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00,
    };
    let link_local = match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
    };
    if ip.is_unspecified() {
        0
    } else if ip.is_loopback() {
        1
    } else if link_local {
        2
    } else if private {
        3
    } else {
        4
    }
}

fn ip_string(ip: IpAddr) -> String {
    ip.to_canonical().to_string()
}

fn peer_id(compressed: &[u8]) -> String {
    let mut proto = Vec::with_capacity(4 + compressed.len());
    proto.extend_from_slice(&[0x08, 0x02, 0x12, compressed.len() as u8]);
    proto.extend_from_slice(compressed);
    let mut mh = Vec::with_capacity(2 + proto.len());
    mh.extend_from_slice(&[0x00, proto.len() as u8]);
    mh.extend_from_slice(&proto);
    bs58::encode(mh).into_string()
}

struct Ports {
    udp: Option<u16>,
    tcp: Option<u16>,
    udp6: Option<u16>,
    tcp6: Option<u16>,
    quic: Option<u16>,
    quic6: Option<u16>,
}

fn with_endpoints(
    mut parsed: ParsedEnr,
    ip4: Option<Ipv4Addr>,
    ip6: Option<Ipv6Addr>,
    ports: &Ports,
) -> ParsedEnr {
    let valid = |ip: IpAddr| !ip.is_multicast();
    let v4 = ip4.map(IpAddr::V4).filter(|ip| valid(*ip));
    let v6 = ip6.map(IpAddr::V6).filter(|ip| valid(*ip));
    let (chosen, udp_chosen, tcp_chosen) = match (v4, v6) {
        (Some(a), Some(b)) if locality_score(a) >= locality_score(b) => (Some(a), ports.udp, ports.tcp),
        (Some(a), None) => (Some(a), ports.udp, ports.tcp),
        (_, Some(b)) => {
            if let IpAddr::V6(v6addr) = b
                && v6addr.to_ipv4_mapped().is_some()
            {
                (Some(b), ports.udp, ports.tcp)
            } else {
                (Some(b), ports.udp6.or(ports.udp), ports.tcp6.or(ports.tcp))
            }
        }
        (None, None) => (None, ports.udp, ports.tcp),
    };
    parsed.ip4 = chosen.filter(|ip| !ip.is_unspecified()).map(ip_string);
    parsed.ip6 = ip6
        .map(IpAddr::V6)
        .filter(|ip| !ip.to_canonical().is_unspecified())
        .map(ip_string);
    parsed.tcp4 = nonzero(tcp_chosen);
    parsed.tcp6 = nonzero(ports.tcp6);
    parsed.udp4 = nonzero(udp_chosen);
    parsed.udp6 = nonzero(ports.udp6);
    parsed.quic4 = nonzero(ports.quic);
    parsed.quic6 = nonzero(ports.quic6);
    parsed
}

/// The compressed secp256k1 public key of an `enr:` record or `enode://` URL, which identifies its
/// node across the records it re-signs. Unlike [`parse`] it does not verify the signature, so it is
/// cheap enough to run over every candidate of a lease.
pub fn node_key(record: &str) -> Option<Vec<u8>> {
    if let Some(url) = record.strip_prefix("enode://") {
        let pubkey = url.split_once('@').map_or(url, |(pubkey, _)| pubkey);
        let key = hex::decode(pubkey).ok()?;
        let (x, y) = key.split_at_checked(32)?;
        let parity = y.last().filter(|_| y.len() == 32)? & 1;
        return Some([&[0x02 | parity], x].concat());
    }
    let encoded = record.strip_prefix("enr:")?.trim_end_matches('=');
    let rlp = base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, encoded).ok()?;
    let mut list = &rlp[..];
    let header = alloy_rlp::Header::decode(&mut list).ok()?;
    if !header.list {
        return None;
    }
    let mut fields = list.get(..header.payload_length)?;
    let mut items = Vec::new();
    while !fields.is_empty() {
        let item = alloy_rlp::Header::decode(&mut fields).ok()?;
        let (payload, rest) = fields.split_at_checked(item.payload_length)?;
        items.push(payload);
        fields = rest;
    }
    items
        .get(2..)?
        .chunks(2)
        .find(|pair| pair.first() == Some(&&b"secp256k1"[..]))
        .and_then(|pair| pair.get(1))
        .map(|key| key.to_vec())
}

/// Parses a node record: a signed `enr:` record, or an `enode://<pubkey>@<host>:<tcp>[?discport=<udp>]`
/// URL, which carries no signature, sequence number or identity scheme.
pub fn parse(record: &str) -> Result<ParsedEnr> {
    if let Some(url) = record.strip_prefix("enode://") {
        return parse_enode(record, url).map_err(|e| anyhow!("failed to parse enr: {e}"));
    }
    if !record.starts_with("enr:") {
        return Err(anyhow!(
            "failed to parse enr: missing 'enr:' prefix for base64-encoded record"
        ));
    }
    let enr: Enr<SigningKey> = record.parse().map_err(|e| anyhow!("failed to parse enr: {e}"))?;
    let ports = Ports {
        udp: enr.udp4(),
        tcp: enr.tcp4(),
        udp6: enr.udp6(),
        tcp6: enr.tcp6(),
        quic: enr.get_decodable("quic").and_then(Result::ok),
        quic6: enr.get_decodable("quic6").and_then(Result::ok),
    };
    let secp256k1 = raw_bytes(&enr, "secp256k1");
    let parsed = ParsedEnr {
        enr: record.to_string(),
        signature: enr.signature().to_vec(),
        seq: enr.seq(),
        id: enr.id(),
        node_id: hex::encode(enr.node_id().raw()),
        peer_id: secp256k1.as_deref().map(peer_id),
        secp256k1,
        eth2: raw_bytes(&enr, "eth2"),
        attnets: raw_bytes(&enr, "attnets"),
        syncnets: raw_bytes(&enr, "syncnets"),
        cgc: raw_bytes(&enr, "cgc"),
        nfd: raw_bytes(&enr, "nfd"),
        ..ParsedEnr::default()
    };
    Ok(with_endpoints(parsed, enr.ip4(), enr.ip6(), &ports))
}

fn parse_enode(record: &str, url: &str) -> Result<ParsedEnr> {
    let (pubkey, address) = match url.split_once('@') {
        Some((pubkey, address)) => (pubkey, Some(address)),
        None => (url, None),
    };
    let key = hex::decode(pubkey).map_err(|e| anyhow!("invalid public key ({e})"))?;
    if key.len() != 64 {
        return Err(anyhow!("invalid public key (wrong length, want 128 hex chars)"));
    }
    let mut sec1 = Vec::with_capacity(65);
    sec1.push(0x04);
    sec1.extend_from_slice(&key);
    let key = enr::k256::ecdsa::VerifyingKey::from_sec1_bytes(&sec1)
        .map_err(|_| anyhow!("invalid public key (invalid secp256k1 public key)"))?;
    let compressed = key.to_sec1_point(true).as_bytes().to_vec();
    let mut parsed = ParsedEnr {
        enr: record.to_string(),
        id: Some(String::new()),
        node_id: hex::encode(enr::NodeId::from(key).raw()),
        peer_id: Some(peer_id(&compressed)),
        secp256k1: Some(compressed),
        ..ParsedEnr::default()
    };
    let Some(address) = address else {
        return Ok(parsed);
    };
    let (host_port, query) = address.split_once('?').unwrap_or((address, ""));
    let (host, tcp) = match host_port.rsplit_once(':') {
        Some((host, port)) => (host.trim_start_matches('[').trim_end_matches(']'), port),
        None => (host_port, ""),
    };
    let tcp: u16 = tcp.parse().map_err(|_| anyhow!("invalid port"))?;
    let mut udp = tcp;
    for pair in query.split('&') {
        if let Some(discport) = pair.strip_prefix("discport=")
            && !discport.is_empty()
        {
            udp = discport
                .parse()
                .map_err(|_| anyhow!("invalid discport in query"))?;
        }
    }
    let (ip4, ip6) = match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => (Some(v4), None),
        Ok(IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => (Some(v4), None),
            None => (None, Some(v6)),
        },
        Err(_) => (None, None),
    };
    let ports = Ports {
        udp: Some(udp),
        tcp: Some(tcp),
        udp6: None,
        tcp6: None,
        quic: None,
        quic6: None,
    };
    parsed = with_endpoints(parsed, ip4, ip6, &ports);
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_record() {
        let r = parse("enr:-Iq4QCxbKw-XHdkvUcbd5-bJ8vEtyJr5jD3sg3XCwnkWXWwOEcuWWTrev8TnIcSsatTVd2LseQy1wH8u97vPGlxismiGAZerck1AgmlkgnY0gmlwhKdHDm2Jc2VjcDI1NmsxoQJJ3h8aUO3GJHv-bdvHtsQZ2OEisutelYfGjXO4lSg8BYN1ZHCCIzI").unwrap();
        assert_eq!(r.id.as_deref(), Some("v4"));
        assert_eq!(r.ip4.as_deref(), Some("167.71.14.109"));
        assert_eq!(r.udp4, Some(9010));
        assert_eq!(r.tcp4, None);
        assert!(r.peer_id.unwrap().starts_with("16Uiu2"));
        assert_eq!(r.node_id.len(), 64);
    }

    #[test]
    fn a_node_has_one_key_across_its_records_and_url() {
        let secret = SigningKey::from_slice(&[7; 32]).unwrap();
        let point = secret.verifying_key().to_sec1_point(false);
        let url = format!("enode://{}@10.3.58.6:30303", hex::encode(&point.as_bytes()[1..]));
        let resigned: Vec<String> = [1, 2]
            .map(|seq| {
                Enr::builder()
                    .seq(seq)
                    .ip4(Ipv4Addr::new(10, 3, 58, 6))
                    .build(&secret)
                    .unwrap()
                    .to_base64()
            })
            .to_vec();
        let other = Enr::builder()
            .build(&SigningKey::from_slice(&[8; 32]).unwrap())
            .unwrap()
            .to_base64();

        let key = node_key(&url).unwrap();
        assert_eq!(key, parse(&resigned[0]).unwrap().secp256k1.unwrap());
        assert_eq!(node_key(&resigned[0]).as_ref(), Some(&key));
        assert_eq!(node_key(&resigned[1]).as_ref(), Some(&key));
        assert_ne!(node_key(&other).as_ref(), Some(&key));
        assert_eq!(node_key("enr:-coordinate-test"), None);
    }

    #[test]
    fn parses_enode_urls() {
        let key = "6c5d1b2f4f1b0f1d6a9c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f60718293a4b5c6";
        let secret = SigningKey::from_slice(&hex::decode(key).unwrap()).unwrap();
        let point = secret.verifying_key().to_sec1_point(false);
        let pubkey = hex::encode(&point.as_bytes()[1..]);
        let record: Enr<SigningKey> = Enr::builder()
            .ip4(Ipv4Addr::new(10, 3, 58, 6))
            .tcp4(30303)
            .udp4(30301)
            .build(&secret)
            .unwrap();
        let signed = parse(&record.to_base64()).unwrap();

        let r = parse(&format!("enode://{pubkey}@10.3.58.6:30303?discport=30301")).unwrap();
        assert_eq!(r.node_id, signed.node_id);
        assert_eq!(r.secp256k1, signed.secp256k1);
        assert_eq!(r.peer_id, signed.peer_id);
        assert_eq!(
            (r.ip4.as_deref(), r.tcp4, r.udp4),
            (Some("10.3.58.6"), Some(30303), Some(30301))
        );
        assert_eq!((r.seq, r.signature.len(), r.id.as_deref()), (0, 0, Some("")));

        let r = parse(&format!("enode://{pubkey}@[2001:db8::1]:30303")).unwrap();
        assert_eq!(
            (r.ip4.as_deref(), r.ip6.as_deref()),
            (Some("2001:db8::1"), Some("2001:db8::1"))
        );
        assert_eq!((r.tcp4, r.udp4), (Some(30303), Some(30303)));

        let r = parse(&format!("enode://{pubkey}")).unwrap();
        assert_eq!((r.ip4, r.tcp4), (None, None));

        assert!(parse(&format!("enode://{pubkey}@10.3.58.6")).is_err());
        assert!(parse("enode://abcd@10.3.58.6:30303").is_err());
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("").is_err());
        assert!(parse("enr:abc").is_err());
    }
}
