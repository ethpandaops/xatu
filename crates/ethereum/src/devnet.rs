use std::time::Duration;

use anyhow::{Context as _, Result, bail};

/// The metadata files a devnet publishes under its network config URL.
pub struct Files {
    pub genesis: Vec<u8>,
    pub config: Vec<u8>,
    pub genesis_validators_root: Vec<u8>,
    pub boot_nodes: Vec<u8>,
    /// `None` when the devnet publishes no `enodes.txt`.
    pub enodes: Option<Vec<u8>>,
}

const GENESIS: &str = "metadata/genesis.json";
const CONFIG: &str = "metadata/config.yaml";
const GVR: &str = "metadata/genesis_validators_root.txt";
const BOOT_NODES: &str = "metadata/bootstrap_nodes.txt";
const ENODES: &str = "metadata/enodes.txt";

/// Fetches the metadata files under `url` concurrently, failing with
/// `failed to fetch <file>` when a file other than `enodes.txt` is missing.
pub async fn fetch(url: &str) -> Result<Files> {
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
    Ok(Files {
        genesis: required(GENESIS, genesis)?,
        config: required(CONFIG, config)?,
        genesis_validators_root: required(GVR, gvr)?,
        boot_nodes: required(BOOT_NODES, boot)?,
        enodes: enodes.ok(),
    })
}

/// The trimmed lines of a metadata file that start with `prefix`.
pub fn lines_with_prefix(data: &[u8], prefix: &str) -> Vec<String> {
    String::from_utf8_lossy(data)
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with(prefix))
        .map(String::from)
        .collect()
}
