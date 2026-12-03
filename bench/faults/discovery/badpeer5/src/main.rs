//! A discv5 node whose routing table holds one record per relay case: a public node, nodes on loopback, private,
//! link-local, special-purpose, multicast and unspecified addresses, a node with a UDP port of 1024 or less and one
//! without a TCP port. It answers FINDNODE from that table, so every case reaches a crawler that queries it. Whether
//! the crawler accepts the local addresses depends on how local the listen address is.
//!
//! usage: badpeer5 <listen ip:port> <out file>
//!
//! The out file gets one line per case, tab separated: the case name, the node id and the ENR, starting with this
//! node itself as "boot".

use std::{fs, net::Ipv4Addr, net::SocketAddrV4};

use anyhow::{Context, Result, anyhow};
use discv5::{ConfigBuilder, Discv5, Enr, ListenConfig};
use enr::CombinedKey;

const CASES: [(&str, Ipv4Addr, u16, Option<u16>); 9] = [
    ("public", Ipv4Addr::new(240, 0, 0, 7), 30303, Some(30303)),
    ("loopback", Ipv4Addr::new(127, 0, 0, 2), 30303, Some(30303)),
    ("private", Ipv4Addr::new(10, 1, 2, 3), 30303, Some(30303)),
    ("link-local", Ipv4Addr::new(169, 254, 1, 2), 30303, Some(30303)),
    ("special", Ipv4Addr::new(198, 51, 100, 7), 30303, Some(30303)),
    ("multicast", Ipv4Addr::new(224, 0, 0, 7), 30303, Some(30303)),
    ("unspecified", Ipv4Addr::UNSPECIFIED, 30303, Some(30303)),
    ("low-udp-port", Ipv4Addr::new(240, 0, 0, 9), 1000, Some(30303)),
    ("no-tcp-port", Ipv4Addr::new(240, 0, 0, 10), 30303, None),
];

fn record(key: &CombinedKey, ip: Ipv4Addr, udp: u16, tcp: Option<u16>) -> Result<Enr> {
    let mut builder = Enr::builder();
    builder.ip4(ip).udp4(udp);
    if let Some(tcp) = tcp {
        builder.tcp4(tcp);
    }
    builder.build(key).map_err(|e| anyhow!("{e:?}"))
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let listen: SocketAddrV4 = args.next().context("listen address")?.parse()?;
    let out = args.next().context("out file")?;

    let key = CombinedKey::generate_secp256k1();
    let local = record(&key, *listen.ip(), listen.port(), Some(30303))?;
    let local_id = local.node_id().raw();
    let mut lines = vec![format!("boot\t{}\t{}", hex::encode(local_id), local.to_base64())];
    let mut records = Vec::new();
    for (name, ip, udp, tcp) in CASES {
        let enr = loop {
            let enr = record(&CombinedKey::generate_secp256k1(), ip, udp, tcp)?;
            if (enr.node_id().raw()[0] ^ local_id[0]) & 0x80 != 0 {
                break enr;
            }
        };
        lines.push(format!(
            "{name}\t{}\t{}",
            hex::encode(enr.node_id().raw()),
            enr.to_base64()
        ));
        records.push(enr);
    }

    let config = ConfigBuilder::new(ListenConfig::from_ip((*listen.ip()).into(), listen.port())).build();
    let mut disc = Discv5::new(local, key, config).map_err(|e| anyhow!(e))?;
    disc.start().await.map_err(|e| anyhow!("{e:?}"))?;
    for enr in records {
        disc.add_enr(enr).map_err(|e| anyhow!(e))?;
    }
    fs::write(&out, lines.join("\n") + "\n")?;
    eprintln!("listening on {listen}");
    tokio::signal::ctrl_c().await?;
    Ok(())
}
