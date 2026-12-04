use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use types::{ChainSpec, Config, Epoch, EthSpecId, GnosisEthSpec, Hash256, MainnetEthSpec, MinimalEthSpec};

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

fn chain_spec(config: &[u8]) -> Result<ChainSpec> {
    let mut config: Config = serde_yaml::from_slice(config)?;
    if config.preset_base.is_empty() {
        config.preset_base = EthSpecId::Mainnet.to_string();
    }
    let spec = match config.eth_spec_id() {
        Some(EthSpecId::Minimal) => config.apply_to_chain_spec::<MinimalEthSpec>(&ChainSpec::minimal()),
        Some(EthSpecId::Gnosis) => config.apply_to_chain_spec::<GnosisEthSpec>(&ChainSpec::gnosis()),
        Some(EthSpecId::Mainnet) => config.apply_to_chain_spec::<MainnetEthSpec>(&ChainSpec::mainnet()),
        None => None,
    }
    .ok_or_else(|| anyhow!("unsupported preset {:?}", config.preset_base))?;
    if spec.fulu_fork_epoch.is_some() && spec.electra_fork_epoch.is_none() {
        bail!("FULU_FORK_EPOCH is set without ELECTRA_FORK_EPOCH");
    }
    Ok(spec)
}

fn fork_digests(spec: &ChainSpec, gvr: Hash256) -> Vec<String> {
    let mut digests: Vec<String> = Vec::new();
    for epoch in std::iter::once(Epoch::new(0)).chain(spec.all_digest_epochs()) {
        let digest = format!("0x{}", hex::encode(spec.compute_fork_digest(gvr, epoch)));
        if !digests.contains(&digest) {
            digests.push(digest);
        }
    }
    digests
}

fn parse(genesis: &[u8], config: &[u8], gvr: &[u8], boot: &[u8], enodes: Option<&[u8]>) -> Result<Devnet> {
    let genesis: alloy_genesis::Genesis = serde_json::from_slice(genesis)
        .context("failed to unmarshal genesis")
        .context("failed to parse genesis.json")?;
    let genesis_chain_id = genesis.config.chain_id;
    let genesis_hash = reth_chainspec::ChainSpec::from_genesis(genesis).genesis_hash();
    let spec = chain_spec(config).context("failed to parse config.yaml")?;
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
    Ok(Devnet {
        chain_id,
        fork_id_hash: format!("0x{:08x}", crc32fast::hash(genesis_hash.as_slice())),
        fork_digests: fork_digests(&spec, gvr),
        boot_nodes: lines_with_prefix(boot, "enr:"),
        enodes: enodes.map_or_else(Vec::new, |data| lines_with_prefix(data, "enode://")),
    })
}

#[cfg(test)]
mod tests {
    use axum::{Router, http::StatusCode, routing::get};

    use super::*;

    const GENESIS: &str = r#"{"config":{"chainId":7032118028},"nonce":"0x0","timestamp":"0x0","extraData":"0x","gasLimit":"0x1c9c380","difficulty":"0x1","alloc":{}}"#;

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
            (super::GENESIS, GENESIS.to_string()),
            (super::CONFIG, CONFIG.to_string()),
            (GVR, gvr.to_string()),
            (BOOT_NODES, "enr:-abc\n# comment\n\nenr:-def\n".to_string()),
            (ENODES, "enode://abc@1.2.3.4:30303\nenr:-skip\n".to_string()),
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

    #[tokio::test]
    async fn fork_digests_are_the_spec_digests_of_every_digest_epoch() {
        let gvr = format!("0x{}\n", "ab".repeat(32));
        let devnet = fetch(&serve_devnet(devnet_files(&gvr)).await).await.unwrap();
        assert_eq!(devnet.chain_id, 7_032_118_028);
        assert_eq!(devnet.boot_nodes, vec!["enr:-abc", "enr:-def"]);
        assert_eq!(devnet.enodes, vec!["enode://abc@1.2.3.4:30303"]);
        assert_eq!(
            devnet.fork_digests,
            vec!["0x5ead4f1f", "0x3f7e1972", "0x7ca35944"]
        );
    }

    #[tokio::test]
    async fn rejects_bad_validators_root() {
        let err = fetch(&serve_devnet(devnet_files("0x1234")).await)
            .await
            .unwrap_err();
        assert_eq!(
            format!("{err:#}"),
            "failed to parse genesis_validators_root.txt: invalid genesis validators root length: 4"
        );
    }
}
