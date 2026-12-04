use std::{
    sync::{
        Arc, RwLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use alloy_json_rpc::RpcError;
use alloy_primitives::B256;
use alloy_pubsub::RawSubscription;
use alloy_rpc_client::{ClientBuilder, RpcClient, WsConnect};
use alloy_transport::{TransportError, TransportErrorKind, TransportResult};
use anyhow::{Result, anyhow, bail};
use serde_json::value::RawValue;
use tokio_util::sync::CancellationToken;

use super::tx::decode_uint64;
use crate::config::ExecutionConfig;

const COMPONENT: &str = "execution/client";
const MAINNET_CHAIN_ID: u64 = 1;
const METADATA_REFRESH: Duration = Duration::from_mins(5);
const SUBSCRIPTION_BUFFER: usize = 20_000;

#[derive(Debug, Clone, Default)]
pub(crate) struct ClientMetadata {
    pub(crate) implementation: String,
    pub(crate) version: String,
    pub(crate) version_major: String,
    pub(crate) version_minor: String,
    pub(crate) version_patch: String,
    pub(crate) initialized: bool,
}

fn without_url(e: TransportError) -> TransportError {
    match e {
        RpcError::Transport(TransportErrorKind::Custom(err)) => {
            RpcError::Transport(TransportErrorKind::Custom(match err
                .downcast::<alloy_transport_http::reqwest::Error>()
            {
                Ok(e) => Box::new(e.without_url()),
                Err(err) => err,
            }))
        }
        other => other,
    }
}

pub(crate) fn parse_client_version(client_version: &str) -> ClientMetadata {
    let split = |s: &str, sep: char| -> Vec<String> {
        s.split(sep)
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .collect()
    };
    let mut meta = ClientMetadata {
        initialized: true,
        ..Default::default()
    };
    let parts = split(client_version, '/');
    let Some(implementation) = parts.first() else {
        meta.implementation = client_version.to_string();
        return meta;
    };
    meta.implementation.clone_from(implementation);
    let Some(version) = parts.get(1) else {
        return meta;
    };
    let version = version.strip_prefix('v').unwrap_or(version);
    let core = version.split(['-', '+']).next().unwrap_or(version);
    let numbers = split(core, '.');
    let at = |i: usize| numbers.get(i).cloned().unwrap_or_default();
    meta.version_major = at(0);
    meta.version_minor = at(1);
    meta.version_patch = at(2);
    meta.version = version.to_string();
    meta
}

#[derive(Debug, Clone, Default)]
pub(crate) struct StateSize {
    pub(crate) account_bytes: String,
    pub(crate) account_trienode_bytes: String,
    pub(crate) account_trienodes: String,
    pub(crate) accounts: String,
    pub(crate) block_number: String,
    pub(crate) contract_code_bytes: String,
    pub(crate) contract_codes: String,
    pub(crate) state_root: String,
    pub(crate) storage_bytes: String,
    pub(crate) storage_trienode_bytes: String,
    pub(crate) storage_trienodes: String,
    pub(crate) storages: String,
}

pub(crate) fn hex_to_decimal(s: &str) -> Result<String> {
    if s.is_empty() {
        return Ok("0".to_string());
    }
    let invalid = || anyhow!("invalid hex string: {s}");
    let (negative, body) = match s.as_bytes()[0] {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    let lower = body.to_ascii_lowercase();
    let (radix, digits, prefixed) = if let Some(d) = lower.strip_prefix("0x") {
        (16, d, true)
    } else if let Some(d) = lower.strip_prefix("0b") {
        (2, d, true)
    } else if let Some(d) = lower.strip_prefix("0o") {
        (8, d, true)
    } else if lower.len() > 1 && lower.starts_with('0') {
        (8, &lower[1..], true)
    } else {
        (10, lower.as_str(), false)
    };
    let digits = if prefixed {
        if digits.ends_with('_') || digits.contains("__") {
            return Err(invalid());
        }
        digits.replace('_', "")
    } else {
        digits.to_string()
    };
    if digits.is_empty() {
        return Err(invalid());
    }
    let value = alloy_primitives::U512::from_str_radix(&digits, radix).map_err(|_| invalid())?;
    if negative && !value.is_zero() {
        Ok(format!("-{value}"))
    } else {
        Ok(value.to_string())
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawStateSize {
    account_bytes: Option<String>,
    account_trienode_bytes: Option<String>,
    account_trienodes: Option<String>,
    accounts: Option<String>,
    block_number: Option<String>,
    contract_code_bytes: Option<String>,
    contract_codes: Option<String>,
    state_root: Option<String>,
    storage_bytes: Option<String>,
    storage_trienode_bytes: Option<String>,
    storage_trienodes: Option<String>,
    storages: Option<String>,
}

pub(crate) struct Client {
    config: Arc<ExecutionConfig>,
    http: RpcClient,
    ws: tokio::sync::Mutex<Option<RpcClient>>,
    meta: RwLock<(String, ClientMetadata)>,
    chain_id: AtomicU64,
    cancel: CancellationToken,
}

impl Client {
    async fn dial_ws(address: &str) -> TransportResult<RpcClient> {
        let client = ClientBuilder::default()
            .ws(WsConnect::new(address).with_max_retries(0))
            .await?;
        if let Some(frontend) = client.pubsub_frontend() {
            frontend.set_channel_size(SUBSCRIPTION_BUFFER);
        }
        Ok(client)
    }

    pub(crate) async fn new(config: Arc<ExecutionConfig>, cancel: CancellationToken) -> Result<Arc<Self>> {
        if config.websocket_enabled && config.ws_address.is_empty() {
            bail!("WSAddress is required");
        }
        if config.rpc_address.is_empty() {
            bail!("RPCAddress is required");
        }
        let ws = if config.websocket_enabled {
            let ws = Self::dial_ws(&config.ws_address)
                .await
                .map_err(|e| anyhow!("failed to dial execution node WebSocket: {e}"))?;
            tracing::debug!(
                module = "sentry",
                component = COMPONENT,
                address = %xatu_common::redact::origin(&config.ws_address),
                "Connected to execution node WS endpoint"
            );
            Some(ws)
        } else {
            None
        };
        let url = config
            .rpc_address
            .parse()
            .map_err(|e| anyhow!("failed to dial execution node RPC: {e}"))?;
        let http_client = alloy_transport_http::reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| anyhow!("failed to dial execution node RPC: {e}"))?;
        let http = ClientBuilder::default().http_with_client(http_client, url);
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            address = %xatu_common::redact::origin(&config.rpc_address),
            "Connected to execution node RPC endpoint"
        );
        Ok(Arc::new(Self {
            config,
            http,
            ws: tokio::sync::Mutex::new(ws),
            meta: RwLock::new((String::new(), ClientMetadata::default())),
            chain_id: AtomicU64::new(MAINNET_CHAIN_ID),
            cancel,
        }))
    }

    pub(crate) async fn start(self: &Arc<Self>) -> Result<()> {
        self.refresh_metadata()
            .await
            .map_err(|e| anyhow!("failed to get client version: {e}"))?;
        self.init_signer().await;
        let (version, meta) = self
            .meta
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        tracing::info!(
            module = "sentry",
            component = COMPONENT,
            client_version = %version,
            client_implementation = %meta.implementation,
            ws_address = %xatu_common::redact::origin(&self.config.ws_address),
            rpc_address = %xatu_common::redact::origin(&self.config.rpc_address),
            "Connected to execution client"
        );
        let me = self.clone();
        tokio::spawn(async move {
            let mut t =
                tokio::time::interval_at(tokio::time::Instant::now() + METADATA_REFRESH, METADATA_REFRESH);
            loop {
                tokio::select! {
                    () = me.cancel.cancelled() => return,
                    _ = t.tick() => {}
                }
                if let Err(e) = me.refresh_metadata().await {
                    tracing::warn!(module = "sentry", component = COMPONENT, error = %e, "Failed to refresh execution client metadata");
                }
            }
        });
        Ok(())
    }

    pub(crate) async fn stop(&self) {
        tracing::info!(
            module = "sentry",
            component = COMPONENT,
            "Stopping execution client"
        );
        self.cancel.cancel();
        self.ws.lock().await.take();
    }

    async fn refresh_metadata(&self) -> Result<()> {
        let version: String = self.call("web3_clientVersion", ()).await?;
        let meta = parse_client_version(&version);
        *self
            .meta
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = (version, meta);
        Ok(())
    }

    async fn init_signer(&self) {
        let chain_id = match self.call::<_, String>("eth_chainId", ()).await {
            Err(e) => {
                tracing::warn!(module = "sentry", component = COMPONENT, error = %e, "Failed to get chain ID, using mainnet as default");
                MAINNET_CHAIN_ID
            }
            Ok(hex) => match decode_uint64(&hex) {
                Ok(id) => id,
                Err(e) => {
                    tracing::warn!(module = "sentry", component = COMPONENT, error = %e, "Failed to decode chain ID, using mainnet as default");
                    MAINNET_CHAIN_ID
                }
            },
        };
        self.chain_id.store(chain_id, Ordering::Relaxed);
    }

    pub(crate) fn chain_id(&self) -> u64 {
        self.chain_id.load(Ordering::Relaxed)
    }

    pub(crate) fn metadata(&self) -> ClientMetadata {
        self.meta
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .1
            .clone()
    }

    pub(crate) async fn call<P, R>(&self, method: &'static str, params: P) -> Result<R>
    where
        P: alloy_json_rpc::RpcSend,
        R: alloy_json_rpc::RpcRecv,
    {
        Ok(self.http.request(method, params).await.map_err(without_url)?)
    }

    pub(crate) async fn batch<P: alloy_json_rpc::RpcSend>(
        &self,
        method: &'static str,
        params: &[P],
    ) -> Result<Vec<Result<Box<RawValue>>>> {
        if params.is_empty() {
            return Ok(Vec::new());
        }
        let mut batch = self.http.new_batch();
        let mut waiters = Vec::with_capacity(params.len());
        for p in params {
            waiters.push(batch.add_call::<_, Box<RawValue>>(method, p)?);
        }
        batch
            .send()
            .await
            .map_err(|e| anyhow!("batch call failed: {}", without_url(e)))?;
        let mut out = Vec::with_capacity(waiters.len());
        for w in waiters {
            out.push(w.await.map_err(|e| without_url(e).into()));
        }
        Ok(out)
    }

    pub(crate) async fn subscribe(&self, kind: &'static str) -> Result<(RpcClient, B256, RawSubscription)> {
        if !self.config.websocket_enabled {
            bail!("websocket client not initialized");
        }
        let mut ws = self.ws.lock().await;
        if self.cancel.is_cancelled() {
            bail!("client is closed");
        }
        for attempt in 0..2 {
            let client = if let Some(c) = ws.as_ref() {
                c.clone()
            } else {
                let c = Self::dial_ws(&self.config.ws_address).await?;
                *ws = Some(c.clone());
                c
            };
            match client.request::<_, B256>("eth_subscribe", (kind,)).await {
                Ok(id) => {
                    let sub = client.get_raw_subscription(id).await?;
                    return Ok((client, id, sub));
                }
                Err(e) => {
                    if attempt == 0 && e.as_transport_err().is_some() {
                        *ws = None;
                        continue;
                    }
                    return Err(e.into());
                }
            }
        }
        bail!("websocket client not initialized")
    }

    pub(crate) async fn debug_state_size(&self, block: &str) -> Result<StateSize> {
        let block = if block.is_empty() { "latest" } else { block };
        let raw: Box<RawValue> = self
            .call("debug_stateSize", (block,))
            .await
            .map_err(|e| anyhow!("debug_stateSize call failed: {e}"))?;
        let r: RawStateSize =
            serde_json::from_str(raw.get()).map_err(|e| anyhow!("debug_stateSize call failed: {e}"))?;
        let conv = |name: &str, v: Option<String>| -> Result<String> {
            hex_to_decimal(&v.unwrap_or_default()).map_err(|e| anyhow!("failed to convert {name}: {e}"))
        };
        Ok(StateSize {
            account_bytes: conv("AccountBytes", r.account_bytes)?,
            account_trienode_bytes: conv("AccountTrienodeBytes", r.account_trienode_bytes)?,
            account_trienodes: conv("AccountTrienodes", r.account_trienodes)?,
            accounts: conv("Accounts", r.accounts)?,
            block_number: conv("BlockNumber", r.block_number)?,
            contract_code_bytes: conv("ContractCodeBytes", r.contract_code_bytes)?,
            contract_codes: conv("ContractCodes", r.contract_codes)?,
            state_root: r.state_root.unwrap_or_default(),
            storage_bytes: conv("StorageBytes", r.storage_bytes)?,
            storage_trienode_bytes: conv("StorageTrienodeBytes", r.storage_trienode_bytes)?,
            storage_trienodes: conv("StorageTrienodes", r.storage_trienodes)?,
            storages: conv("Storages", r.storages)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_versions_parse_like_ethcore() {
        let m = parse_client_version("Geth/v1.15.11-stable-36b2371c/linux-amd64/go1.24.3");
        assert_eq!(
            (m.implementation.as_str(), m.version.as_str()),
            ("Geth", "1.15.11-stable-36b2371c")
        );
        assert_eq!(
            (
                m.version_major.as_str(),
                m.version_minor.as_str(),
                m.version_patch.as_str()
            ),
            ("1", "15", "11")
        );
        let m = parse_client_version("reth/v1.4.8+abc");
        assert_eq!((m.version.as_str(), m.version_patch.as_str()), ("1.4.8+abc", "8"));
        let m = parse_client_version("Nethermind");
        assert_eq!(
            (m.implementation.as_str(), m.version.as_str()),
            ("Nethermind", "")
        );
        assert_eq!(parse_client_version("").implementation, "");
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

    fn assert_no_secrets(err: &str) {
        for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
            assert!(!err.contains(secret), "{secret} in {err}");
        }
    }

    #[tokio::test]
    async fn rpc_errors_leave_out_the_address() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = closed.local_addr().unwrap().port();
        drop(closed);
        let truncated = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{").await;
        for port in [refused, truncated] {
            let config = ExecutionConfig {
                rpc_address: format!(
                    "http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET?key=QUERYSECRET"
                ),
                ..ExecutionConfig::default()
            };
            let client = Client::new(Arc::new(config), CancellationToken::new())
                .await
                .unwrap();
            let call = client
                .call::<_, String>("web3_clientVersion", ())
                .await
                .unwrap_err();
            assert_no_secrets(&format!("{call:#}"));
            let batch = client.batch("eth_chainId", &[()]).await.unwrap_err();
            assert_no_secrets(&format!("{batch:#}"));
        }
        let config = ExecutionConfig {
            websocket_enabled: true,
            ws_address: format!("ws://USERSECRET:PASSSECRET@127.0.0.1:{refused}/PATHSECRET?key=QUERYSECRET"),
            rpc_address: format!("http://127.0.0.1:{refused}"),
            ..ExecutionConfig::default()
        };
        let Err(ws) = Client::new(Arc::new(config), CancellationToken::new()).await else {
            unreachable!("dialed a closed port");
        };
        assert_no_secrets(&format!("{ws:#}"));
    }

    #[test]
    fn state_size_numbers_convert_like_big_int_set_string() {
        assert_eq!(hex_to_decimal("0x1a").unwrap(), "26");
        assert_eq!(hex_to_decimal("").unwrap(), "0");
        assert_eq!(hex_to_decimal("123").unwrap(), "123");
        assert_eq!(hex_to_decimal("0o17").unwrap(), "15");
        assert_eq!(hex_to_decimal("017").unwrap(), "15");
        assert!(hex_to_decimal("0xzz").is_err());
        assert!(hex_to_decimal("0x").is_err());
    }
}
