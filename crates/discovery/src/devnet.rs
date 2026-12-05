use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, anyhow};
use types::{ChainSpec, Epoch, Hash256};
use xatu_common::bytes::hex0x;
use xatu_ethereum::{
    devnet::lines_with_prefix,
    rpcbootstrap::{Bootstrap, scheduled_fork_hashes},
};

use crate::beacon::chain_spec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Devnet {
    pub(crate) chain_id: u64,
    pub(crate) fork_id_hashes: Vec<String>,
    pub(crate) fork_digests: Vec<String>,
    pub(crate) boot_nodes: Vec<String>,
    pub(crate) enodes: Vec<String>,
}

pub(crate) async fn fetch(url: &str, bootstrap_rpc_url: &str) -> Result<Devnet> {
    let files = xatu_ethereum::devnet::fetch(url).await?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (mut devnet, execution) = parse(
        &files.genesis,
        &files.config,
        &files.genesis_validators_root,
        &files.boot_nodes,
        files.enodes.as_deref(),
        now,
    )?;
    if let Some(hashes) = eth_config_fork_hashes(bootstrap_rpc_url, execution).await {
        devnet.fork_id_hashes = hashes;
    }
    Ok(devnet)
}

async fn eth_config_fork_hashes(
    bootstrap_rpc_url: &str,
    execution: reth_chainspec::ChainSpec,
) -> Option<Vec<String>> {
    if bootstrap_rpc_url.is_empty() {
        return None;
    }
    let hashes = match Bootstrap::shared_with_chain(bootstrap_rpc_url, execution) {
        Ok(bootstrap) => bootstrap.eth_config_fork_hashes().await,
        Err(e) => Err(e),
    };
    match hashes {
        Ok(Some(hashes)) => Some(hashes),
        Ok(None) => {
            tracing::warn!(
                "Execution bootstrap RPC does not serve eth_config, using the fork ID hashes of the devnet genesis"
            );
            None
        }
        Err(e) => {
            tracing::warn!(
                error = format!("{e:#}"),
                "Failed to fetch eth_config from the execution bootstrap RPC, using the fork ID hashes of the devnet genesis"
            );
            None
        }
    }
}

fn fork_digests(spec: &ChainSpec, gvr: Hash256) -> Vec<String> {
    let mut digests: Vec<String> = Vec::new();
    for epoch in std::iter::once(Epoch::new(0)).chain(spec.all_digest_epochs()) {
        let digest = hex0x(&spec.compute_fork_digest(gvr, epoch));
        if !digests.contains(&digest) {
            digests.push(digest);
        }
    }
    digests
}

fn parse(
    genesis: &[u8],
    config: &[u8],
    gvr: &[u8],
    boot: &[u8],
    enodes: Option<&[u8]>,
    now: u64,
) -> Result<(Devnet, reth_chainspec::ChainSpec)> {
    let genesis: alloy_genesis::Genesis = serde_json::from_slice(genesis)
        .context("failed to unmarshal genesis")
        .context("failed to parse genesis.json")?;
    let genesis_chain_id = genesis.config.chain_id;
    let execution = reth_chainspec::ChainSpec::from_genesis(genesis);
    let spec = serde_yaml::from_slice(config)
        .map_err(anyhow::Error::from)
        .and_then(chain_spec)
        .context("failed to parse config.yaml")?;
    let chain_id = match spec.deposit_chain_id {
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
    let gvr = Hash256::from_slice(
        &hex::decode(gvr)
            .map_err(|e| anyhow!("invalid hex: {e}"))
            .context("failed to parse genesis_validators_root.txt")?,
    );
    let devnet = Devnet {
        chain_id,
        fork_id_hashes: scheduled_fork_hashes(&execution, now),
        fork_digests: fork_digests(&spec, gvr),
        boot_nodes: lines_with_prefix(boot, "enr:"),
        enodes: enodes.map_or_else(Vec::new, |data| lines_with_prefix(data, "enode://")),
    };
    Ok((devnet, execution))
}

#[cfg(test)]
mod tests {
    use axum::{Router, http::StatusCode, routing::get};

    use super::*;

    const GENESIS: &str = r#"{"config":{"chainId":7032118028,"shanghaiTime":0,"cancunTime":0,"pragueTime":0,"osakaTime":0,"bpo1Time":1000,"amsterdamTime":4000000000},"nonce":"0x0","timestamp":"0x10","extraData":"0x","gasLimit":"0x1c9c380","difficulty":"0x1","alloc":{}}"#;

    const CONFIG: &str = "PRESET_BASE: mainnet
MIN_GENESIS_ACTIVE_VALIDATOR_COUNT: 64
MIN_GENESIS_TIME: 1700000000
GENESIS_FORK_VERSION: 0x10000038
GENESIS_DELAY: 60
ALTAIR_FORK_VERSION: 0x20000038
ALTAIR_FORK_EPOCH: 0
BELLATRIX_FORK_VERSION: 0x30000038
BELLATRIX_FORK_EPOCH: 0
CAPELLA_FORK_VERSION: 0x40000038
CAPELLA_FORK_EPOCH: 0
DENEB_FORK_VERSION: 0x50000038
DENEB_FORK_EPOCH: 0
ELECTRA_FORK_VERSION: 0x60000038
ELECTRA_FORK_EPOCH: 0
FULU_FORK_VERSION: 0x70000038
FULU_FORK_EPOCH: 10
GLOAS_FORK_VERSION: 0x80000038
GLOAS_FORK_EPOCH: 18446744073709551615
SECONDS_PER_SLOT: 12
MIN_VALIDATOR_WITHDRAWABILITY_DELAY: 256
SHARD_COMMITTEE_PERIOD: 256
INACTIVITY_SCORE_BIAS: 4
INACTIVITY_SCORE_RECOVERY_RATE: 16
EJECTION_BALANCE: 16000000000
MIN_PER_EPOCH_CHURN_LIMIT: 4
CHURN_LIMIT_QUOTIENT: 65536
PROPOSER_SCORE_BOOST: 40
DEPOSIT_CHAIN_ID: 7032118028
DEPOSIT_NETWORK_ID: 7032118028
DEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa
MAX_BLOBS_PER_BLOCK_ELECTRA: 9
ETH1_FOLLOW_DISTANCE: 2048
SECONDS_PER_ETH1_BLOCK: 12
BLOB_SCHEDULE:
  - EPOCH: 20
    MAX_BLOBS_PER_BLOCK: 15
";

    async fn serve_devnet(files: Vec<(&'static str, String)>) -> String {
        let mut app = Router::new();
        for (file, body) in files {
            app = app.route(&format!("/{file}"), get(move || async move { body }));
        }
        let app = app.fallback(|| async { StatusCode::NOT_FOUND });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{address}/")
    }

    fn devnet_files(gvr: &str) -> Vec<(&'static str, String)> {
        vec![
            ("metadata/genesis.json", GENESIS.to_string()),
            ("metadata/config.yaml", CONFIG.to_string()),
            ("metadata/genesis_validators_root.txt", gvr.to_string()),
            (
                "metadata/bootstrap_nodes.txt",
                "enr:-abc\n# comment\n\nenr:-def\n".to_string(),
            ),
            (
                "metadata/enodes.txt",
                "enode://abc@1.2.3.4:30303\nenr:-skip\n".to_string(),
            ),
        ]
    }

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
            let err = format!("{:#}", fetch(&url, "").await.unwrap_err());
            assert!(
                err.starts_with("failed to fetch metadata/genesis.json: "),
                "{err}"
            );
            for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
                assert!(!err.contains(secret), "{secret} in {err}");
            }
        }
    }

    #[tokio::test]
    async fn fork_digests_are_the_spec_digests_of_every_digest_epoch() {
        let gvr = format!("0x{}\n", "ab".repeat(32));
        let devnet = fetch(&serve_devnet(devnet_files(&gvr)).await, "").await.unwrap();
        assert_eq!(devnet.chain_id, 7_032_118_028);
        assert_eq!(devnet.boot_nodes, vec!["enr:-abc", "enr:-def"]);
        assert_eq!(devnet.enodes, vec!["enode://abc@1.2.3.4:30303"]);
        assert_eq!(
            devnet.fork_digests,
            vec!["0x5ead4f1f", "0x3f7e1972", "0x7ca35944"]
        );
    }

    async fn bootstrap_rpc(eth_config: Option<serde_json::Value>) -> String {
        use axum::{Json, routing::post};
        use serde_json::{Value, json};
        let app = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| async move {
                let zero = format!("0x{}", "00".repeat(32));
                let result = match (req["method"].as_str(), &eth_config) {
                    (Some("net_version"), _) => json!("7032118028"),
                    (Some("eth_getBlockByNumber"), _) => json!({
                        "parentHash": zero, "sha3Uncles": zero, "miner": format!("0x{}", "00".repeat(20)),
                        "stateRoot": zero, "transactionsRoot": zero, "receiptsRoot": zero,
                        "logsBloom": format!("0x{}", "00".repeat(256)), "difficulty": "0x0", "number": "0x5",
                        "gasLimit": "0x1c9c380", "gasUsed": "0x0", "timestamp": "0x7d0", "extraData": "0x",
                        "mixHash": zero, "nonce": "0x0000000000000000",
                    }),
                    (Some("eth_config"), Some(config)) => config.clone(),
                    _ => {
                        return Json(json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": -32601, "message": "method not found"}}));
                    }
                };
                Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": result}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        format!("http://{address}")
    }

    async fn fork_id_hashes(bootstrap_rpc_url: &str) -> Vec<String> {
        let gvr = format!("0x{}", "ab".repeat(32));
        let devnet = serve_devnet(devnet_files(&gvr)).await;
        fetch(&devnet, bootstrap_rpc_url).await.unwrap().fork_id_hashes
    }

    #[tokio::test(start_paused = true)]
    async fn fork_id_hashes_follow_the_genesis_fork_schedule_without_a_bootstrap_rpc() {
        let current_then_after_the_scheduled_fork = ["0xc48586fe", "0x199271c9"];
        assert_eq!(fork_id_hashes("").await, current_then_after_the_scheduled_fork);
        let no_eth_config = bootstrap_rpc(None).await;
        assert_eq!(
            fork_id_hashes(&no_eth_config).await,
            current_then_after_the_scheduled_fork
        );
    }

    #[tokio::test(start_paused = true)]
    async fn fork_id_hashes_come_from_the_bootstrap_eth_config() {
        let fork = |time: u64, id: &str| serde_json::json!({"activationTime": time, "forkId": id});
        let rpc = bootstrap_rpc(Some(serde_json::json!({
            "current": fork(1000, "0x05842a50"),
            "next": fork(2000, "0x0a0b0c0d"),
            "last": fork(3000, "0x01020304"),
        })))
        .await;
        assert_eq!(
            fork_id_hashes(&rpc).await,
            ["0x05842a50", "0x0a0b0c0d", "0x01020304"]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn the_bootstrap_rpc_serves_the_devnet_chain() {
        let rpc = bootstrap_rpc(None).await;
        fork_id_hashes(&rpc).await;

        let status = Bootstrap::shared(&rpc)
            .unwrap()
            .status(reth_eth_wire::EthVersion::Eth69, None)
            .await
            .unwrap();

        assert_eq!(
            (
                format!("{:?}", status.genesis()),
                hex0x(&status.forkid().hash.0),
                status.forkid().next,
            ),
            (
                "0x53da3876c39e5425447936e8a8ed95490b401f871449098f78ca7c06a6808364".to_string(),
                "0xc48586fe".to_string(),
                4_000_000_000,
            )
        );
    }

    #[tokio::test]
    async fn rejects_bad_validators_root() {
        let err = fetch(&serve_devnet(devnet_files("0x1234")).await, "")
            .await
            .unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "failed to parse genesis_validators_root.txt: invalid genesis validators root length: 4"
        );
    }
}
