use std::{str::FromStr, time::Duration};

use alloy_primitives::B256;
use anyhow::{Context as _, Result, anyhow, bail};
use reth_chainspec::ChainSpec;
use reth_network_peers::NodeRecord;
use xatu_common::forkid;

const REQUIRED: [&str; 4] = [
    "metadata/genesis.json",
    "metadata/config.yaml",
    "metadata/genesis_validators_root.txt",
    "metadata/bootstrap_nodes.txt",
];
const ENODES: &str = "metadata/enodes.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Devnet {
    pub(crate) chain_id: u64,
    pub(crate) genesis_hash: B256,
    pub(crate) fork_id_hash: String,
    pub(crate) fork_id_hashes: Vec<String>,
    pub(crate) boot_nodes: usize,
    pub(crate) enodes: Vec<String>,
}

pub(crate) async fn fetch(url: &str) -> Result<Devnet> {
    if url.is_empty() {
        bail!("url is required");
    }
    let base = url.trim_end_matches('/');
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()?;
    let get = |file: &'static str| {
        let client = client.clone();
        let url = format!("{base}/{file}");
        async move {
            let res = client
                .get(&url)
                .send()
                .await
                .map_err(reqwest::Error::without_url)?;
            if !res.status().is_success() {
                bail!("unexpected status code: {}", res.status().as_u16());
            }
            Ok::<_, anyhow::Error>(res.bytes().await?.to_vec())
        }
    };
    let (genesis, config, gvr, boot, enodes) = tokio::join!(
        get(REQUIRED[0]),
        get(REQUIRED[1]),
        get(REQUIRED[2]),
        get(REQUIRED[3]),
        get(ENODES)
    );
    let required = |name: &str, res: Result<Vec<u8>>| res.with_context(|| format!("failed to fetch {name}"));
    let genesis = required(REQUIRED[0], genesis)?;
    let config = required(REQUIRED[1], config)?;
    let gvr = required(REQUIRED[2], gvr)?;
    let boot = required(REQUIRED[3], boot)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut devnet = parse(&genesis, &config, &gvr, enodes.ok().as_deref(), now)?;
    devnet.boot_nodes = String::from_utf8_lossy(&boot)
        .lines()
        .filter(|l| l.trim().starts_with("enr:"))
        .count();
    Ok(devnet)
}

pub(crate) fn parse(
    genesis: &[u8],
    config: &[u8],
    gvr: &[u8],
    enodes: Option<&[u8]>,
    now: u64,
) -> Result<Devnet> {
    let raw: serde_json::Value = serde_json::from_slice(genesis).context("failed to parse genesis.json")?;
    let genesis: alloy_genesis::Genesis =
        serde_json::from_slice(genesis).context("failed to parse genesis.json")?;
    let genesis_chain_id = genesis.config.chain_id;
    let genesis_time = genesis.timestamp;
    let genesis_hash = ChainSpec::from_genesis(genesis).genesis_hash();
    let fork_hashes = forkid::fork_hashes(
        genesis_hash,
        genesis_time,
        raw.get("config")
            .and_then(serde_json::Value::as_object)
            .unwrap_or(&serde_json::Map::new()),
        now,
    );
    let fork_hash = |h: &reth_chainspec::ForkHash| format!("0x{}", hex::encode(h.0));
    let config = xatu_common::config::parse_yaml_wide_ints(config).context("failed to parse config.yaml")?;
    let chain_id = match config.get("DEPOSIT_CHAIN_ID") {
        Some(serde_yaml::Value::Number(n)) => n.as_u64().unwrap_or_default(),
        Some(serde_yaml::Value::String(s)) => s.parse().unwrap_or_default(),
        _ => 0,
    };
    let chain_id = if chain_id == 0 { genesis_chain_id } else { chain_id };
    let gvr = String::from_utf8_lossy(gvr);
    let gvr = gvr.trim().trim_start_matches("0x");
    if gvr.len() != 64 {
        return Err(anyhow!("invalid genesis validators root length: {}", gvr.len()))
            .context("failed to parse genesis_validators_root.txt");
    }
    hex::decode(gvr).context("failed to parse genesis_validators_root.txt")?;
    let enodes = enodes.map_or_else(Vec::new, |data| {
        String::from_utf8_lossy(data)
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with("enode://"))
            .map(|l| NodeRecord::from_str(l).map_or_else(|_| l.to_string(), |r| r.to_string()))
            .collect()
    });
    Ok(Devnet {
        chain_id,
        genesis_hash,
        fork_id_hash: fork_hash(&fork_hashes.current),
        fork_id_hashes: fork_hashes.all.iter().map(fork_hash).collect(),
        boot_nodes: 0,
        enodes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn serve(reply: &'static [u8]) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let _ = stream.read(&mut [0u8; 4096]).await;
                let _ = stream.write_all(reply).await;
            }
        });
        port
    }

    #[tokio::test]
    async fn fetch_errors_leave_out_the_url() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = closed.local_addr().unwrap().port();
        drop(closed);
        let truncated = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{").await;
        for port in [refused, truncated] {
            let url = format!("http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET/?token=QUERYSECRET");
            let err = format!("{:#}", fetch(&url).await.unwrap_err());
            assert!(
                err.starts_with("failed to fetch metadata/genesis.json: "),
                "{err}"
            );
            for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
                assert!(!err.contains(secret), "{secret} in {err}");
            }
        }
    }

    #[test]
    fn parses_metadata_and_derives_fork_id_from_genesis() {
        let genesis = br#"{"config":{"chainId":7032118028},"nonce":"0x0","timestamp":"0x0","extraData":"0x","gasLimit":"0x1c9c380","difficulty":"0x1","alloc":{}}"#;
        let gvr = format!("0x{}\n", "ab".repeat(32));
        let devnet = parse(
            genesis,
            b"DEPOSIT_CHAIN_ID: 7032118028\nDEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa\n",
            gvr.as_bytes(),
            Some(b"enode://abc@1.2.3.4:30303\nenr:-skip\n"),
            0,
        )
        .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(devnet.chain_id, 7_032_118_028);
        assert_eq!(devnet.enodes, vec!["enode://abc@1.2.3.4:30303"]);
        assert_eq!(devnet.fork_id_hashes, std::slice::from_ref(&devnet.fork_id_hash));
    }

    #[test]
    fn genesis_hash_matches_go_ethereum() {
        let genesis = include_bytes!("../tests/fixtures/devnet-genesis.json");
        let gvr = "00".repeat(32);
        let devnet = parse(genesis, b"{}", gvr.as_bytes(), None, 0).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(
            format!("{:#x}", devnet.genesis_hash),
            "0xe6cc1db0de9c429cfbf3ec5e7591e5fa079f717d01977668ef42327c167ac107"
        );
        assert_eq!(devnet.fork_id_hash, "0x02dde7e5");
        assert_eq!(devnet.chain_id, 7_032_118_028);
    }

    #[test]
    fn enodes_take_the_form_discovery_records() {
        let id = "ab".repeat(64);
        let enodes = format!(
            "enode://{id}@206.189.9.55:30303?discport=30303\nenode://{id}@1.2.3.4:30303?discport=30304\nenode://not-a-node\n"
        );
        let genesis = br#"{"config":{"chainId":1},"gasLimit":"0x1","difficulty":"0x1","alloc":{}}"#;
        let devnet = parse(
            genesis,
            b"{}",
            "00".repeat(32).as_bytes(),
            Some(enodes.as_bytes()),
            0,
        )
        .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(
            devnet.enodes,
            [
                format!("enode://{id}@206.189.9.55:30303"),
                format!("enode://{id}@1.2.3.4:30303?discport=30304"),
                "enode://not-a-node".to_string(),
            ]
        );
    }

    #[test]
    fn rejects_bad_validators_root() {
        let genesis = br#"{"config":{"chainId":1},"gasLimit":"0x1","difficulty":"0x1","alloc":{}}"#;
        assert!(parse(genesis, b"{}", b"0x1234", None, 0).is_err());
    }
}
