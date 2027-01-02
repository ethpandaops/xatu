use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    str::FromStr,
};

use alloy_rlp::Decodable;
use anyhow::{Result, anyhow};
use discv5::Enr;
use enr::NodeId;
use reth_chainspec::EnrForkIdEntry;
use reth_discv4::{DiscoveryUpdate, NodeRecord};
use reth_network_peers::{AnyNode, id2pk};
use xatu_common::bytes::hex0x;

const MIN_DISCOVERY_UDP_PORT: u16 = 1024;

fn is_private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

fn is_link_local(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_unicast_link_local(),
    }
}

fn is_lan(ip: IpAddr) -> bool {
    ip.to_canonical().is_loopback() || is_link_local(ip) || is_private(ip)
}

const SPECIAL_V4: [(Ipv4Addr, u32); 14] = [
    (Ipv4Addr::UNSPECIFIED, 8),
    (Ipv4Addr::new(192, 0, 0, 0), 29),
    (Ipv4Addr::new(192, 0, 0, 9), 32),
    (Ipv4Addr::new(192, 0, 0, 170), 32),
    (Ipv4Addr::new(192, 0, 0, 171), 32),
    (Ipv4Addr::new(192, 0, 2, 0), 24),
    (Ipv4Addr::new(192, 31, 196, 0), 24),
    (Ipv4Addr::new(192, 52, 193, 0), 24),
    (Ipv4Addr::new(192, 88, 99, 0), 24),
    (Ipv4Addr::new(192, 175, 48, 0), 24),
    (Ipv4Addr::new(198, 18, 0, 0), 15),
    (Ipv4Addr::new(198, 51, 100, 0), 24),
    (Ipv4Addr::new(203, 0, 113, 0), 24),
    (Ipv4Addr::BROADCAST, 32),
];

const SPECIAL_V6: [(Ipv6Addr, u32); 11] = [
    (Ipv6Addr::new(0x100, 0, 0, 0, 0, 0, 0, 0), 64),
    (Ipv6Addr::new(0x2001, 0, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 1, 0, 0, 0, 0, 0, 1), 128),
    (Ipv6Addr::new(0x2001, 2, 0, 0, 0, 0, 0, 0), 48),
    (Ipv6Addr::new(0x2001, 3, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 4, 0x112, 0, 0, 0, 0, 0), 48),
    (Ipv6Addr::new(0x2001, 5, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2001, 0x10, 0, 0, 0, 0, 0, 0), 28),
    (Ipv6Addr::new(0x2001, 0x20, 0, 0, 0, 0, 0, 0), 28),
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),
    (Ipv6Addr::new(0x2002, 0, 0, 0, 0, 0, 0, 0), 16),
];

fn is_special(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            ip.is_multicast()
                || SPECIAL_V4
                    .iter()
                    .any(|(net, bits)| u32::from(ip) >> (32 - bits) == u32::from(*net) >> (32 - bits))
        }
        IpAddr::V6(ip) => {
            ip.is_multicast()
                || SPECIAL_V6
                    .iter()
                    .any(|(net, bits)| u128::from(ip) >> (128 - bits) == u128::from(*net) >> (128 - bits))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Scope {
    Wan,
    Lan,
    Loopback,
}

impl Scope {
    pub(crate) fn of(ip: IpAddr) -> Self {
        let ip = ip.to_canonical();
        if ip.is_loopback() {
            Self::Loopback
        } else if is_lan(ip) {
            Self::Lan
        } else {
            Self::Wan
        }
    }
}

pub(crate) fn relayable(sender: Scope, ip: IpAddr, udp_port: u16) -> bool {
    let ip = ip.to_canonical();
    udp_port > MIN_DISCOVERY_UDP_PORT
        && !ip.is_unspecified()
        && !is_special(ip)
        && (!ip.is_loopback() || sender == Scope::Loopback)
        && (!is_lan(ip) || sender >= Scope::Lan)
}

fn locality(ip: IpAddr) -> u8 {
    if ip.is_unspecified() {
        0
    } else if ip.is_loopback() {
        1
    } else if is_link_local(ip) {
        2
    } else if is_private(ip) {
        3
    } else {
        4
    }
}

fn endpoint(enr: &Enr) -> Option<(IpAddr, Option<u16>)> {
    let v4 = enr
        .ip4()
        .filter(|ip| !ip.is_multicast())
        .map(|ip| (IpAddr::V4(ip), enr.udp4()));
    let v6 = enr
        .ip6()
        .filter(|ip| !ip.is_multicast())
        .map(|ip| match ip.to_ipv4_mapped() {
            Some(mapped) => (IpAddr::V4(mapped), enr.udp4()),
            None => (IpAddr::V6(ip), enr.udp6().or(enr.udp4())),
        });
    match (v4, v6) {
        (Some(v4), Some(v6)) => Some(if locality(v4.0) >= locality(v6.0) { v4 } else { v6 }),
        (v4, v6) => v4.or(v6),
    }
}

pub(crate) fn keep_enr(enr: &Enr, local: NodeId) -> bool {
    let Some((ip, _)) = endpoint(enr) else {
        return false;
    };
    enr.node_id() != local && enr.tcp4().is_some() && !is_private(ip)
}

pub(crate) fn relayed_enr(sender: Scope, enr: &Enr) -> bool {
    endpoint(enr).is_some_and(|(ip, udp)| relayable(sender, ip, udp.unwrap_or(0)))
}

pub(crate) fn v5_scope(boot: &[Enr]) -> Scope {
    boot.iter()
        .filter_map(|b| endpoint(b).map(|(ip, _)| Scope::of(ip)))
        .max()
        .unwrap_or(Scope::Wan)
}

pub(crate) fn v4_scope(boot: &[NodeRecord]) -> Scope {
    boot.iter()
        .map(|b| Scope::of(b.address))
        .max()
        .unwrap_or(Scope::Wan)
}

pub(crate) fn keep_record(record: &NodeRecord, local: &NodeRecord) -> bool {
    record.id != local.id && record.tcp_port != 0 && id2pk(record.id).is_ok()
}

/// Whether `record` is an execution node's record that names a fork ID hash outside `fork_id_hashes`.
/// An empty `fork_id_hashes` allows every fork.
pub(crate) fn on_other_fork(record: &str, fork_id_hashes: &[String]) -> bool {
    if fork_id_hashes.is_empty() {
        return false;
    }
    let Ok(enr) = Enr::from_str(record) else {
        return false;
    };
    enr.get_raw_rlp("eth")
        .and_then(|mut raw| EnrForkIdEntry::decode(&mut raw).ok())
        .is_some_and(|entry| !fork_id_hashes.contains(&hex0x(&entry.fork_id.hash.0)))
}

pub(crate) fn parse_v5_boot(records: &[String]) -> Result<Vec<Enr>> {
    records
        .iter()
        .filter(|r| r.starts_with("enr:"))
        .map(|r| Enr::from_str(r).map_err(|e| anyhow!("invalid boot node {r}: {e}")))
        .collect()
}

pub(crate) fn parse_v4_boot(records: &[String]) -> Result<Vec<NodeRecord>> {
    records
        .iter()
        .map(|r| {
            let node = AnyNode::from_str(r).map_err(|e| anyhow!("invalid boot node {r}: {e}"))?;
            match node {
                AnyNode::NodeRecord(n) => Ok(n),
                AnyNode::Enr(enr) => {
                    NodeRecord::try_from(&enr).map_err(|e| anyhow!("invalid boot node {r}: {e}"))
                }
                _ => Err(anyhow!("invalid boot node {r}: missing endpoint")),
            }
        })
        .collect()
}

// reth's `DiscoveryUpdate` does not say which peer relayed a record, so its records are checked as if
// relayed from the network the boot nodes are on, as discv5's `Discovered` events are.
pub(crate) fn found_v4(update: DiscoveryUpdate, scope: Scope, local: &NodeRecord) -> Vec<NodeRecord> {
    flatten(update)
        .into_iter()
        .filter(|r| relayable(scope, r.address, r.udp_port) && keep_record(r, local))
        .collect()
}

fn flatten(update: DiscoveryUpdate) -> Vec<NodeRecord> {
    match update {
        DiscoveryUpdate::Added(r) | DiscoveryUpdate::DiscoveredAtCapacity(r) => vec![r],
        DiscoveryUpdate::Batch(batch) => batch.into_iter().flat_map(flatten).collect(),
        DiscoveryUpdate::EnrForkId(..) | DiscoveryUpdate::Removed(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use enr::CombinedKey;
    use reth_chainspec::{ForkHash, ForkId};
    use reth_network_peers::PeerId;

    use super::*;

    const ENR: &str = "enr:-Ju4QMLAw-zYfRQe4g0Zm1meVnifDXm8pSF5_YPPJeg1T-CpHtILwIKcSiRp8z-2227SV9Hwh0Y3YbhEmv7IfHoAlVkBg2V0aMvKhMN2z4uEaTCwV4JpZIJ2NIJpcIR_TQABiXNlY3AyNTZrMaEDzhNegyc_-MJ3hR1OgyB24XPbiBv7JAM2xWf3-80ju72DdGNwgnZfg3VkcIJ2Xw";

    #[test]
    fn enr_strings_round_trip() {
        let enr = Enr::from_str(ENR).unwrap();
        assert_eq!(enr.to_base64(), ENR);
        assert!(keep_enr(&enr, NodeId::random()));
    }

    #[test]
    fn v4_boot_nodes_accept_enr_and_enode() {
        let parsed = parse_v4_boot(&[ENR.to_string()]).unwrap();
        assert_eq!(parsed[0].address, IpAddr::V4(Ipv4Addr::new(127, 77, 0, 1)));
        assert_eq!(parsed[0].udp_port, 30303);
        let enode = parsed[0].to_string();
        assert!(enode.starts_with("enode://") && enode.ends_with("@127.77.0.1:30303"));
        assert_eq!(parse_v4_boot(&[enode]).unwrap(), parsed);
    }

    #[test]
    fn v4_records_with_a_public_key_off_the_curve_are_dropped() {
        let key = "f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e8855863";
        let valid = NodeRecord::from_str(&format!("enode://{key}6b@1.2.3.4:30303")).unwrap();
        let off_curve = NodeRecord::from_str(&format!("enode://{key}6c@1.2.3.5:30303")).unwrap();
        let mut local = valid;
        local.id = PeerId::random();
        assert!(keep_record(&valid, &local));
        assert!(!keep_record(&off_curve, &local));
    }

    #[test]
    fn records_on_another_fork_are_told_apart_by_their_eth_entry() {
        let record = |hash: Option<[u8; 4]>| {
            let mut enr = Enr::builder();
            enr.ip4(Ipv4Addr::new(1, 2, 3, 4)).tcp4(30303);
            if let Some(hash) = hash {
                let next = 1_800_000_000;
                enr.add_value(
                    "eth",
                    &EnrForkIdEntry::from(ForkId {
                        hash: ForkHash(hash),
                        next,
                    }),
                );
            }
            enr.build(&CombinedKey::generate_secp256k1()).unwrap().to_base64()
        };
        let forks = ["0x24cec591".to_string(), "0x70e022a7".to_string()];
        assert!(!on_other_fork(&record(Some([0x24, 0xce, 0xc5, 0x91])), &forks));
        assert!(!on_other_fork(&record(Some([0x70, 0xe0, 0x22, 0xa7])), &forks));
        assert!(on_other_fork(&record(Some([0x07, 0xc9, 0x46, 0x2e])), &forks));
        assert!(!on_other_fork(&record(None), &forks));
        assert!(!on_other_fork(&record(Some([0x07, 0xc9, 0x46, 0x2e])), &[]));
    }

    #[test]
    fn relayed_addresses_follow_devp2p_relay_rules() {
        let addrs = [
            "0.0.0.0",
            "0.1.2.3",
            "::",
            "127.0.0.2",
            "::1",
            "10.1.2.3",
            "172.16.5.4",
            "192.168.1.1",
            "169.254.1.2",
            "fe80::1",
            "fc00::1",
            "198.51.100.7",
            "192.0.2.1",
            "203.0.113.5",
            "198.19.0.1",
            "192.0.0.9",
            "192.0.0.8",
            "192.0.0.10",
            "224.0.0.7",
            "ff02::1",
            "255.255.255.255",
            "2001:db8::1",
            "2002::1",
            "2001:4:112::1",
            "2001:1::1",
            "2001:1::2",
            "240.0.0.7",
            "8.8.8.8",
            "100.64.0.1",
            "2a01::1",
            "::ffff:10.1.2.3",
            "::ffff:8.8.8.8",
            "::ffff:198.51.100.7",
        ];
        let (t, f) = (true, false);
        let expected = [
            (
                "127.0.0.1",
                [
                    f, f, f, t, t, t, t, t, t, t, t, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    t, t, f,
                ],
            ),
            (
                "169.254.0.1",
                [
                    f, f, f, f, f, t, t, t, t, t, t, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    t, t, f,
                ],
            ),
            (
                "10.0.0.1",
                [
                    f, f, f, f, f, t, t, t, t, t, t, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    t, t, f,
                ],
            ),
            (
                "8.8.4.4",
                [
                    f, f, f, f, f, f, f, f, f, f, f, f, f, f, f, f, t, t, f, f, f, f, f, f, f, t, t, t, t, t,
                    f, t, f,
                ],
            ),
        ];
        for (sender, want) in expected {
            let scope = Scope::of(sender.parse().unwrap());
            let got: Vec<bool> = addrs
                .iter()
                .map(|a| relayable(scope, a.parse().unwrap(), 30303))
                .collect();
            assert_eq!(got, want, "relayed by {sender}");
        }
        let public = "8.8.8.8".parse().unwrap();
        assert!(!relayable(Scope::Wan, public, 1024));
        assert!(relayable(Scope::Wan, public, 1025));
    }

    #[test]
    fn v4_table_updates_from_public_boot_nodes_drop_local_and_special_addresses() {
        let key = "f7ffb507330f49100835d0bf09fa1a1361fc4b372c3ccc36000eaf6e91040475a7219f216fb2bb821468d8553e09a955a68a3aab84c41238d422c8e8855863";
        let record = |addr: &str| NodeRecord::from_str(&format!("enode://{key}6b@{addr}")).unwrap();
        let mut local = record("1.2.3.4:30303");
        local.id = PeerId::random();
        let (wan, loopback) = (
            v4_scope(&[record("8.8.4.4:30303")]),
            v4_scope(&[record("127.77.0.1:30303")]),
        );
        assert_eq!((wan, loopback), (Scope::Wan, Scope::Loopback));
        let update = || {
            DiscoveryUpdate::Batch(vec![
                DiscoveryUpdate::Added(record("8.8.8.8:30303")),
                DiscoveryUpdate::Added(record("10.1.2.3:30303")),
                DiscoveryUpdate::DiscoveredAtCapacity(record("127.0.0.2:30303")),
                DiscoveryUpdate::Added(record("169.254.1.2:30303")),
                DiscoveryUpdate::Added(record("198.51.100.7:30303")),
                DiscoveryUpdate::DiscoveredAtCapacity(record("9.9.9.9:1000")),
                DiscoveryUpdate::Added(record("[::ffff:192.168.1.1]:30303")),
            ])
        };
        assert_eq!(found_v4(update(), wan, &local), vec![record("8.8.8.8:30303")]);
        assert_eq!(
            found_v4(update(), loopback, &local),
            vec![
                record("8.8.8.8:30303"),
                record("10.1.2.3:30303"),
                record("127.0.0.2:30303"),
                record("169.254.1.2:30303"),
                record("[::ffff:192.168.1.1]:30303"),
            ]
        );
    }

    #[test]
    fn v5_records_relayed_from_public_boot_nodes_drop_local_and_special_addresses() {
        let key = CombinedKey::generate_secp256k1();
        let record =
            |ip: Ipv4Addr, udp: u16| Enr::builder().ip4(ip).udp4(udp).tcp4(30303).build(&key).unwrap();
        let public_boot = [record(Ipv4Addr::new(8, 8, 4, 4), 30303)];
        let loopback_boot = [record(Ipv4Addr::new(127, 77, 0, 1), 30303)];
        let (wan, loopback) = (v5_scope(&public_boot), v5_scope(&loopback_boot));
        assert_eq!((wan, loopback), (Scope::Wan, Scope::Loopback));
        assert!(relayed_enr(wan, &record(Ipv4Addr::new(240, 0, 0, 7), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(127, 0, 0, 2), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(169, 254, 1, 2), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(198, 51, 100, 7), 30303)));
        assert!(!relayed_enr(wan, &record(Ipv4Addr::new(240, 0, 0, 7), 1000)));
        assert!(relayed_enr(loopback, &record(Ipv4Addr::new(127, 0, 0, 2), 30303)));
        assert!(!relayed_enr(
            loopback,
            &record(Ipv4Addr::new(198, 51, 100, 7), 30303)
        ));
    }
}
