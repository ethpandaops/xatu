use alloy_primitives::B256;
use anyhow::{Context as _, Result, anyhow};
use reth_chainspec::ChainSpec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Devnet {
    pub(crate) chain_id: u64,
    pub(crate) genesis_hash: B256,
    pub(crate) boot_nodes: usize,
    pub(crate) enodes: Vec<String>,
}

impl Devnet {
    pub(crate) fn fork_id_hash_hex(&self) -> String {
        format!("0x{:08x}", crc32fast::hash(self.genesis_hash.as_slice()))
    }
}

pub(crate) async fn fetch(url: &str) -> Result<Devnet> {
    let files = xatu_common::devnet::fetch(url).await?;
    let mut devnet = parse(
        &files.genesis,
        &files.config,
        &files.genesis_validators_root,
        files.enodes.as_deref(),
    )?;
    devnet.boot_nodes = String::from_utf8_lossy(&files.boot_nodes)
        .lines()
        .filter(|l| l.trim().starts_with("enr:"))
        .count();
    Ok(devnet)
}

pub(crate) fn parse(genesis: &[u8], config: &[u8], gvr: &[u8], enodes: Option<&[u8]>) -> Result<Devnet> {
    let genesis: alloy_genesis::Genesis =
        serde_json::from_slice(genesis).context("failed to parse genesis.json")?;
    let genesis_chain_id = genesis.config.chain_id;
    let genesis_hash = ChainSpec::from_genesis(genesis).genesis_hash();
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
            .map(String::from)
            .collect()
    });
    Ok(Devnet {
        chain_id,
        genesis_hash,
        boot_nodes: 0,
        enodes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_metadata_and_derives_fork_id_from_genesis() {
        let genesis = br#"{"config":{"chainId":7032118028},"nonce":"0x0","timestamp":"0x0","extraData":"0x","gasLimit":"0x1c9c380","difficulty":"0x1","alloc":{}}"#;
        let gvr = format!("0x{}\n", "ab".repeat(32));
        let devnet = parse(
            genesis,
            b"DEPOSIT_CHAIN_ID: 7032118028\nDEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa\n",
            gvr.as_bytes(),
            Some(b"enode://abc@1.2.3.4:30303\nenr:-skip\n"),
        )
        .unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(devnet.chain_id, 7_032_118_028);
        assert_eq!(devnet.enodes, vec!["enode://abc@1.2.3.4:30303"]);
        assert_eq!(devnet.fork_id_hash_hex().len(), 10);
    }

    #[test]
    fn genesis_hash_matches_go_ethereum() {
        let genesis = include_bytes!("../tests/fixtures/devnet-genesis.json");
        let gvr = "00".repeat(32);
        let devnet = parse(genesis, b"{}", gvr.as_bytes(), None).unwrap_or_else(|e| unreachable!("{e}"));
        assert_eq!(
            format!("{:#x}", devnet.genesis_hash),
            "0xe6cc1db0de9c429cfbf3ec5e7591e5fa079f717d01977668ef42327c167ac107"
        );
        assert_eq!(devnet.chain_id, 7_032_118_028);
    }

    #[test]
    fn rejects_bad_validators_root() {
        let genesis = br#"{"config":{"chainId":1},"gasLimit":"0x1","difficulty":"0x1","alloc":{}}"#;
        assert!(parse(genesis, b"{}", b"0x1234", None).is_err());
    }
}
