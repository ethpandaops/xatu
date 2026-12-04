use std::time::Duration;

use alloy_primitives::B256;
use anyhow::{Context as _, Result, anyhow, bail};
use reth_chainspec::ChainSpec;
use serde_yaml::{Mapping, Value};
use sha2::{Digest, Sha256};
use xatu_common::forkid;

const GENESIS: &str = "metadata/genesis.json";
const CONFIG: &str = "metadata/config.yaml";
const GVR: &str = "metadata/genesis_validators_root.txt";
const BOOT_NODES: &str = "metadata/bootstrap_nodes.txt";
const ENODES: &str = "metadata/enodes.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Devnet {
    pub(crate) chain_id: u64,
    pub(crate) fork_id_hash: String,
    pub(crate) fork_id_hashes: Vec<String>,
    pub(crate) fork_digests: Vec<String>,
    pub(crate) boot_nodes: Vec<String>,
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
    let (genesis, config, gvr, boot, enodes) =
        tokio::join!(get(GENESIS), get(CONFIG), get(GVR), get(BOOT_NODES), get(ENODES));
    let required = |name: &str, res: Result<Vec<u8>>| res.with_context(|| format!("failed to fetch {name}"));
    let genesis = required(GENESIS, genesis)?;
    let config = required(CONFIG, config)?;
    let gvr = required(GVR, gvr)?;
    let boot = required(BOOT_NODES, boot)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    parse(&genesis, &config, &gvr, &boot, enodes.ok().as_deref(), now)
}

fn lines_with_prefix(data: &[u8], prefix: &str) -> Vec<String> {
    String::from_utf8_lossy(data)
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(prefix))
        .map(String::from)
        .collect()
}

// An unquoted `0x...` scalar decodes to an integer, which is printed back as `0x%x` without leading zeros.
fn yaml_string(config: &Mapping, key: &str) -> Option<String> {
    match config.get(key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => n.as_i64().map(|v| format!("0x{v:x}")),
        _ => None,
    }
}

fn yaml_u64(config: &Mapping, key: &str) -> u64 {
    match config.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
            .unwrap_or_default(),
        Some(Value::String(s)) => s.parse().unwrap_or_default(),
        _ => 0,
    }
}

fn fork_versions(config: &Mapping) -> Vec<(u64, [u8; 4])> {
    let mut versions = Vec::new();
    for key in config.keys().filter_map(Value::as_str) {
        let Some(fork) = key.strip_suffix("_FORK_VERSION") else {
            continue;
        };
        let Some(text) = yaml_string(config, key) else {
            continue;
        };
        let text = text.strip_prefix("0x").unwrap_or(&text);
        let Some(version) = (text.len() == 8)
            .then(|| hex::decode(text).ok())
            .flatten()
            .and_then(|b| <[u8; 4]>::try_from(b).ok())
        else {
            continue;
        };
        let epoch = if fork.eq_ignore_ascii_case("genesis") {
            0
        } else {
            yaml_u64(config, &format!("{fork}_FORK_EPOCH"))
        };
        if epoch == u64::MAX {
            continue;
        }
        versions.push((epoch, version));
    }
    versions.sort_by_key(|(epoch, _)| *epoch);
    versions
}

fn fork_digest(version: [u8; 4], gvr: &B256) -> String {
    let mut fork_data = [0u8; 64];
    fork_data[..4].copy_from_slice(&version);
    fork_data[32..].copy_from_slice(gvr.as_slice());
    format!("0x{}", hex::encode(&Sha256::digest(fork_data)[..4]))
}

pub(crate) fn parse(
    genesis: &[u8],
    config: &[u8],
    gvr: &[u8],
    boot: &[u8],
    enodes: Option<&[u8]>,
    now: u64,
) -> Result<Devnet> {
    let raw: serde_json::Value = serde_json::from_slice(genesis)
        .context("failed to unmarshal genesis")
        .context("failed to parse genesis.json")?;
    let genesis: alloy_genesis::Genesis = serde_json::from_slice(genesis)
        .context("failed to unmarshal genesis")
        .context("failed to parse genesis.json")?;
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
    let config: Mapping =
        match xatu_common::config::parse_yaml_wide_ints(config).context("failed to parse config.yaml")? {
            Value::Mapping(m) => m,
            _ => Mapping::new(),
        };
    let chain_id = match yaml_u64(&config, "DEPOSIT_CHAIN_ID") {
        0 => genesis_chain_id,
        id => id,
    };
    let gvr = String::from_utf8_lossy(gvr);
    let gvr = gvr.trim();
    let gvr = gvr.strip_prefix("0x").unwrap_or(gvr);
    if gvr.len() != 64 {
        return Err(anyhow!("invalid genesis validators root length: {}", gvr.len()))
            .context("failed to parse genesis_validators_root.txt");
    }
    let gvr = B256::from_slice(
        &hex::decode(gvr)
            .map_err(|e| anyhow!("invalid hex: {e}"))
            .context("failed to parse genesis_validators_root.txt")?,
    );
    Ok(Devnet {
        chain_id,
        fork_id_hash: format!("0x{}", hex::encode(fork_hashes.current.0)),
        fork_id_hashes: fork_hashes
            .all
            .iter()
            .map(|h| format!("0x{}", hex::encode(h.0)))
            .collect(),
        fork_digests: fork_versions(&config)
            .into_iter()
            .map(|(_, v)| fork_digest(v, &gvr))
            .collect(),
        boot_nodes: lines_with_prefix(boot, "enr:"),
        enodes: enodes.map_or_else(Vec::new, |data| lines_with_prefix(data, "enode://")),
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

    const GENESIS: &[u8] = br#"{"config":{"chainId":7032118028},"nonce":"0x0","timestamp":"0x0","extraData":"0x","gasLimit":"0x1c9c380","difficulty":"0x1","alloc":{}}"#;

    #[test]
    fn derives_network_parameters() {
        let config = b"DEPOSIT_CHAIN_ID: 7032118028\nDEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa\nGENESIS_FORK_VERSION: 0x10000038\nALTAIR_FORK_VERSION: 0x20000038\nALTAIR_FORK_EPOCH: 0\nBELLATRIX_FORK_VERSION: '0x30000038'\nBELLATRIX_FORK_EPOCH: 5\nGLOAS_FORK_VERSION: 0x70000038\nGLOAS_FORK_EPOCH: 18446744073709551615\nPHASE0_FORK_VERSION: 0x00000001\n";
        let gvr = format!("0x{}\n", "ab".repeat(32));
        let devnet = parse(
            GENESIS,
            config,
            gvr.as_bytes(),
            b"enr:-abc\n# comment\n\nenr:-def\n",
            Some(b"enode://abc@1.2.3.4:30303\nenr:-skip\n"),
            0,
        )
        .unwrap();
        assert_eq!(devnet.chain_id, 7_032_118_028);
        assert_eq!(devnet.boot_nodes, vec!["enr:-abc", "enr:-def"]);
        assert_eq!(devnet.enodes, vec!["enode://abc@1.2.3.4:30303"]);
        let gvr = B256::from_slice(&[0xab; 32]);
        let mut digests = devnet.fork_digests.clone();
        digests.sort();
        let mut want = vec![
            fork_digest([0x10, 0, 0, 0x38], &gvr),
            fork_digest([0x20, 0, 0, 0x38], &gvr),
            fork_digest([0x30, 0, 0, 0x38], &gvr),
        ];
        want.sort();
        assert_eq!(digests, want);
        assert_eq!(devnet.fork_digests[2], fork_digest([0x30, 0, 0, 0x38], &gvr));
    }

    #[test]
    fn fork_digests_are_fork_data_roots() {
        let gvr: B256 = "0xbb8095d1b2aadfbc87d5981cd3783ce5e4cbb85e81de5a557593ac64c12eba98"
            .parse()
            .unwrap();
        assert_eq!(fork_digest([0x60, 0x68, 0x39, 0x24], &gvr), "0xb8f7097b");
        assert_eq!(fork_digest([0xd0, 0x68, 0x39, 0x24], &gvr), "0x9c14ff73");
    }

    #[test]
    fn missing_deposit_chain_id_falls_back_to_genesis() {
        let devnet = parse(GENESIS, b"{}", "00".repeat(32).as_bytes(), b"", None, 0).unwrap();
        assert_eq!(devnet.chain_id, 7_032_118_028);
        assert_eq!(devnet.fork_digests, Vec::<String>::new());
        assert_eq!(devnet.fork_id_hash.len(), 10);
    }

    #[test]
    fn rejects_bad_validators_root() {
        let err = parse(GENESIS, b"{}", b"0x1234", b"", None, 0).unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "failed to parse genesis_validators_root.txt: invalid genesis validators root length: 4"
        );
    }
}
