use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use alloy_rlp::{Decodable, Header};
use anyhow::{Result, anyhow};
use enr::{Enr, k256::ecdsa::SigningKey};

/// The fields go-ethereum's `enode` and ethcore's ENR parser expose for a node record.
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
    let mut raw = enr.get_raw_rlp(key)?;
    let header = Header::decode(&mut raw).ok()?;
    if header.list || raw.len() < header.payload_length {
        return None;
    }
    Some(raw[..header.payload_length].to_vec())
}

fn port(enr: &Enr<SigningKey>, key: &str) -> Option<u16> {
    let mut raw = enr.get_raw_rlp(key)?;
    u16::decode(&mut raw).ok()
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

fn go_ip_string(ip: IpAddr) -> String {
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

/// Parses and verifies an `enr:` record with go-ethereum's endpoint selection rules.
pub fn parse(record: &str) -> Result<ParsedEnr> {
    if !record.starts_with("enr:") {
        return Err(anyhow!(
            "failed to parse enr: missing 'enr:' prefix for base64-encoded record"
        ));
    }
    let enr: Enr<SigningKey> = record.parse().map_err(|e| anyhow!("failed to parse enr: {e}"))?;
    let ip4 = raw_bytes(&enr, "ip").and_then(|b| <[u8; 4]>::try_from(b.as_slice()).ok().map(Ipv4Addr::from));
    let ip6 =
        raw_bytes(&enr, "ip6").and_then(|b| <[u8; 16]>::try_from(b.as_slice()).ok().map(Ipv6Addr::from));
    let valid = |ip: IpAddr| !ip.is_multicast();
    let v4 = ip4.map(IpAddr::V4).filter(|ip| valid(*ip));
    let v6 = ip6.map(IpAddr::V6).filter(|ip| valid(*ip));
    let udp = port(&enr, "udp");
    let tcp = port(&enr, "tcp");
    let (chosen, udp_chosen, tcp_chosen) = match (v4, v6) {
        (Some(a), Some(b)) if locality_score(a) >= locality_score(b) => (Some(a), udp, tcp),
        (Some(a), None) => (Some(a), udp, tcp),
        (_, Some(b)) => {
            if let IpAddr::V6(v6addr) = b
                && v6addr.to_ipv4_mapped().is_some()
            {
                (Some(b), udp, tcp)
            } else {
                (Some(b), port(&enr, "udp6").or(udp), port(&enr, "tcp6").or(tcp))
            }
        }
        (None, None) => (None, udp, tcp),
    };
    let secp256k1 = raw_bytes(&enr, "secp256k1");
    Ok(ParsedEnr {
        enr: record.to_string(),
        signature: enr.signature().to_vec(),
        seq: enr.seq(),
        id: enr.id(),
        node_id: hex::encode(enr.node_id().raw()),
        peer_id: secp256k1.as_deref().map(peer_id),
        secp256k1,
        ip4: chosen.filter(|ip| !ip.is_unspecified()).map(go_ip_string),
        ip6: ip6
            .map(IpAddr::V6)
            .filter(|ip| !ip.to_canonical().is_unspecified())
            .map(go_ip_string),
        tcp4: nonzero(tcp_chosen),
        tcp6: nonzero(port(&enr, "tcp6")),
        udp4: nonzero(udp_chosen),
        udp6: nonzero(port(&enr, "udp6")),
        quic4: nonzero(port(&enr, "quic")),
        quic6: nonzero(port(&enr, "quic6")),
        eth2: raw_bytes(&enr, "eth2"),
        attnets: raw_bytes(&enr, "attnets"),
        syncnets: raw_bytes(&enr, "syncnets"),
        cgc: raw_bytes(&enr, "cgc"),
        nfd: raw_bytes(&enr, "nfd"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_record_like_go() {
        let r = parse("enr:-Iq4QCxbKw-XHdkvUcbd5-bJ8vEtyJr5jD3sg3XCwnkWXWwOEcuWWTrev8TnIcSsatTVd2LseQy1wH8u97vPGlxismiGAZerck1AgmlkgnY0gmlwhKdHDm2Jc2VjcDI1NmsxoQJJ3h8aUO3GJHv-bdvHtsQZ2OEisutelYfGjXO4lSg8BYN1ZHCCIzI").unwrap();
        assert_eq!(r.id.as_deref(), Some("v4"));
        assert_eq!(r.ip4.as_deref(), Some("167.71.14.109"));
        assert_eq!(r.udp4, Some(9010));
        assert_eq!(r.tcp4, None);
        assert!(r.peer_id.unwrap().starts_with("16Uiu2"));
        assert_eq!(r.node_id.len(), 64);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("").is_err());
        assert!(parse("enr:abc").is_err());
    }
}
