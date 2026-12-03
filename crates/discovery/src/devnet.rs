use std::time::Duration;

use alloy_primitives::{B256, keccak256};
use anyhow::{Context as _, Result, anyhow, bail};
use reth_chainspec::ChainSpec;
use serde_yaml::{Mapping, Value};

const GENESIS: &str = "metadata/genesis.json";
const CONFIG: &str = "metadata/config.yaml";
const GVR: &str = "metadata/genesis_validators_root.txt";
const BOOT_NODES: &str = "metadata/bootstrap_nodes.txt";
const ENODES: &str = "metadata/enodes.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Devnet {
    pub(crate) chain_id: u64,
    pub(crate) fork_id_hash: String,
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
            let res = client.get(&url).send().await?;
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
    parse(&genesis, &config, &gvr, &boot, enodes.ok().as_deref())
}

fn lines_with_prefix(data: &[u8], prefix: &str) -> Vec<String> {
    String::from_utf8_lossy(data)
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(prefix))
        .map(String::from)
        .collect()
}

// go-yaml decodes an unquoted `0x...` scalar to an integer, which Go prints back as `0x%x` without leading
// zeros.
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

// xatu's `networks.ComputeForkDigest` takes the Keccak-256 of `fork_version || genesis_validators_root`, not
// the spec's fork data root.
fn fork_digest(version: [u8; 4], gvr: &B256) -> String {
    let mut data = version.to_vec();
    data.extend_from_slice(gvr.as_slice());
    format!("0x{}", hex::encode(&keccak256(&data)[..4]))
}

pub(crate) fn parse(
    genesis: &[u8],
    config: &[u8],
    gvr: &[u8],
    boot: &[u8],
    enodes: Option<&[u8]>,
) -> Result<Devnet> {
    let genesis: alloy_genesis::Genesis = serde_json::from_slice(genesis)
        .context("failed to unmarshal genesis")
        .context("failed to parse genesis.json")?;
    let genesis_chain_id = genesis.config.chain_id;
    let genesis_hash = ChainSpec::from_genesis(genesis).genesis_hash();
    let config: Mapping =
        match xatu_common::config::parse_go_yaml(config).context("failed to parse config.yaml")? {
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
        fork_id_hash: format!("0x{:08x}", crc32fast::hash(genesis_hash.as_slice())),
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

    const GENESIS: &[u8] = br#"{"config":{"chainId":7032118028},"nonce":"0x0","timestamp":"0x0","extraData":"0x","gasLimit":"0x1c9c380","difficulty":"0x1","alloc":{}}"#;

    #[test]
    fn derives_network_parameters_like_go() {
        let config = b"DEPOSIT_CHAIN_ID: 7032118028\nDEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa\nGENESIS_FORK_VERSION: 0x10000038\nALTAIR_FORK_VERSION: 0x20000038\nALTAIR_FORK_EPOCH: 0\nBELLATRIX_FORK_VERSION: '0x30000038'\nBELLATRIX_FORK_EPOCH: 5\nGLOAS_FORK_VERSION: 0x70000038\nGLOAS_FORK_EPOCH: 18446744073709551615\nPHASE0_FORK_VERSION: 0x00000001\n";
        let gvr = format!("0x{}\n", "ab".repeat(32));
        let devnet = parse(
            GENESIS,
            config,
            gvr.as_bytes(),
            b"enr:-abc\n# comment\n\nenr:-def\n",
            Some(b"enode://abc@1.2.3.4:30303\nenr:-skip\n"),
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
    fn missing_deposit_chain_id_falls_back_to_genesis() {
        let devnet = parse(GENESIS, b"{}", "00".repeat(32).as_bytes(), b"", None).unwrap();
        assert_eq!(devnet.chain_id, 7_032_118_028);
        assert_eq!(devnet.fork_digests, Vec::<String>::new());
        assert_eq!(devnet.fork_id_hash.len(), 10);
    }

    #[test]
    fn rejects_bad_validators_root() {
        let err = parse(GENESIS, b"{}", b"0x1234", b"", None).unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "failed to parse genesis_validators_root.txt: invalid genesis validators root length: 4"
        );
    }
}
