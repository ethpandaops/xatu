use std::{
    collections::{BTreeSet, HashMap},
    sync::{Arc, LazyLock, OnceLock},
    time::{Duration, Instant},
};

use alloy_consensus::{BlockBody, EMPTY_OMMER_ROOT_HASH, EMPTY_ROOT_HASH, Header};
use alloy_eips::{
    BlockHashOrNumber,
    eip4895::{Withdrawal, Withdrawals},
};
use alloy_primitives::{Address, B256, B512, Bytes, Log, LogData, U8, U64, U256, hex};
use alloy_rlp::{BufMut, Encodable};
use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use reth_chainspec::{
    Chain, ChainSpec, EthereumHardfork, ForkCondition, ForkFilter, ForkFilterKey, ForkHash, ForkId, HOODI,
    Head, MAINNET, SEPOLIA, ValidationError,
};
use reth_eth_wire::{
    DisconnectReason, EthVersion, GetBlockHeaders, HelloMessageWithProtocols, Status, StatusEth69,
    StatusMessage, protocol::Protocol,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};

/// The transaction encoding of block bodies on the eth wire protocol.
pub type BroadcastTransaction = alloy_consensus::EthereumTxEnvelope<alloy_consensus::TxEip4844>;

const MAX_HEADERS: u64 = 192;
const MAX_BODIES: usize = 64;
const MAX_RECEIPTS: usize = 64;
const STATUS_TTL: Duration = Duration::from_secs(10);
const STATUS_TIMEOUT: Duration = Duration::from_secs(5);
const HEADERS_TIMEOUT: Duration = Duration::from_secs(10);
const BODIES_TIMEOUT: Duration = Duration::from_secs(15);

fn chain_spec(network_id: u64) -> Option<&'static ChainSpec> {
    match network_id {
        1 => Some(&MAINNET),
        11_155_111 => Some(&SEPOLIA),
        560_048 => Some(&HOODI),
        _ => None,
    }
}

#[derive(Deserialize)]
struct EthConfig {
    current: EthForkConfig,
    next: Option<EthForkConfig>,
    last: Option<EthForkConfig>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EthForkConfig {
    activation_time: u64,
    fork_id: Bytes,
}

fn fork_hash(config: &EthForkConfig) -> Result<ForkHash> {
    let hash = <[u8; 4]>::try_from(config.fork_id.as_ref()).map_err(|_| {
        anyhow!(
            "eth_config forkId must be 4 bytes, got 0x{}",
            hex::encode(&config.fork_id)
        )
    })?;
    Ok(ForkHash(hash))
}

fn eth_config_fork(spec: &ChainSpec, head: Head, config: &EthConfig) -> Result<(ForkId, ForkFilter)> {
    let fork_id = ForkId {
        hash: fork_hash(&config.current)?,
        next: config.next.as_ref().map_or(0, |next| next.activation_time),
    };
    let current = config.current.activation_time;
    let genesis_timestamp = spec.genesis_timestamp();
    let leads_to_current = |hash: ForkHash| {
        if current > genesis_timestamp {
            hash + current == fork_id.hash
        } else {
            hash == fork_id.hash
        }
    };
    let spec_past: BTreeSet<ForkFilterKey> = spec
        .hardforks
        .forks_iter()
        .filter_map(|(_, condition)| match condition {
            ForkCondition::Block(block)
            | ForkCondition::TTD {
                fork_block: Some(block),
                ..
            } if block > 0 => Some(ForkFilterKey::Block(block)),
            ForkCondition::Timestamp(time) if time > genesis_timestamp && time < current => {
                Some(ForkFilterKey::Time(time))
            }
            _ => None,
        })
        .collect();
    let mut hash = ForkHash::from(spec.genesis_hash());
    let mut shared = 0;
    for (index, key) in spec_past.iter().enumerate() {
        hash += u64::from(*key);
        if leads_to_current(hash) {
            shared = index + 1;
        }
    }
    let past = spec_past.into_iter().take(shared);
    let scheduled = std::iter::once(current)
        .chain(config.next.as_ref().map(|next| next.activation_time))
        .map(ForkFilterKey::Time);
    let mut filter = ForkFilter::new(
        head,
        spec.genesis_hash(),
        genesis_timestamp,
        past.chain(scheduled),
    );
    filter.set_current_fork_id(fork_id);
    Ok((fork_id, filter))
}

/// The EIP-2124 fork hashes of `spec` at `timestamp` and after each of its forks scheduled later, as
/// `0x`-prefixed hex, current first. Every block-based fork counts as passed.
pub fn scheduled_fork_hashes(spec: &ChainSpec, timestamp: u64) -> Vec<String> {
    let at = |timestamp| {
        spec.fork_id(&Head {
            number: u64::MAX,
            timestamp,
            ..Head::default()
        })
        .hash
    };
    let scheduled = spec
        .hardforks
        .forks_iter()
        .filter_map(|(_, condition)| condition.as_timestamp())
        .filter(|time| *time > timestamp);
    let mut hashes: Vec<String> = Vec::new();
    for hash in std::iter::once(at(timestamp)).chain(scheduled.map(at)) {
        let hash = format!("0x{}", hex::encode(hash.0));
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    hashes
}

#[derive(Clone)]
pub struct Snapshot {
    network_id: u64,
    genesis: B256,
    terminal_total_difficulty: U256,
    head_number: u64,
    head_hash: B256,
    fork_id: ForkId,
    filter: ForkFilter,
    expires_at: Instant,
}

/// Serves devp2p Status, headers, bodies and receipts to an eth peer from an
/// execution JSON-RPC endpoint.
pub struct Bootstrap {
    url: String,
    http: reqwest::Client,
    chain: OnceLock<Arc<ChainSpec>>,
    status: tokio::sync::Mutex<Option<Snapshot>>,
}

static SHARED: LazyLock<Mutex<HashMap<String, Arc<Bootstrap>>>> = LazyLock::new(Mutex::default);

impl Bootstrap {
    /// Returns the bootstrap for `url`; callers with the same URL share one client and Status cache.
    pub fn shared(url: &str) -> Result<Arc<Self>> {
        let mut shared = SHARED.lock();
        if let Some(existing) = shared.get(url) {
            return Ok(existing.clone());
        }
        let scheme = url.split_once("://").map_or("", |(scheme, _)| scheme);
        match scheme {
            "http" | "https" => {}
            "ws" | "wss" => bail!("websocket JSON-RPC endpoints are not supported by this implementation"),
            "" => bail!("IPC JSON-RPC endpoints are not supported by this implementation"),
            other => bail!("no known transport for URL scheme \"{other}\""),
        }
        let bootstrap = Arc::new(Self {
            url: url.to_string(),
            http: reqwest::Client::builder().build()?,
            chain: OnceLock::new(),
            status: tokio::sync::Mutex::new(None),
        });
        shared.insert(url.to_string(), bootstrap.clone());
        Ok(bootstrap)
    }

    /// Returns the bootstrap for `url`, as [`Bootstrap::shared`] does, serving `chain` whatever
    /// network ID the node reports: a chain such as a devnet, which is not known by its network ID.
    /// The first chain given for a URL is kept.
    pub fn shared_with_chain(url: &str, chain: ChainSpec) -> Result<Arc<Self>> {
        let bootstrap = Self::shared(url)?;
        let _ = bootstrap.chain.set(Arc::new(chain));
        Ok(bootstrap)
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Option<T>> {
        #[derive(Deserialize)]
        struct Response {
            result: Option<Value>,
            error: Option<RpcError>,
        }
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let res = self
            .http
            .post(&self.url)
            .timeout(timeout)
            .json(&body)
            .send()
            .await
            .map_err(|e| anyhow!(post_error(&self.url, e)))?;
        let status = res.status();
        let text = res.bytes().await?;
        if !status.is_success() {
            bail!("{status}: {}", String::from_utf8_lossy(&text));
        }
        let res: Response = serde_json::from_slice(&text)?;
        if let Some(e) = res.error {
            return Err(e.into());
        }
        match res.result {
            None | Some(Value::Null) => Ok(None),
            Some(v) => Ok(Some(serde_json::from_value(v)?)),
        }
    }

    async fn header(&self, block: BlockHashOrNumber, timeout: Duration) -> Result<Option<Header>> {
        match block {
            BlockHashOrNumber::Hash(hash) => {
                self.call("eth_getBlockByHash", json!([hash, false]), timeout)
                    .await
            }
            BlockHashOrNumber::Number(number) => {
                self.call("eth_getBlockByNumber", json!([U64::from(number), false]), timeout)
                    .await
            }
        }
    }

    /// Returns the cached chain-head snapshot, refreshing it when stale.
    pub async fn current_status(&self) -> Result<Snapshot> {
        let mut cache = self.status.lock().await;
        if let Some(snapshot) = cache.as_ref()
            && Instant::now() < snapshot.expires_at
        {
            return Ok(snapshot.clone());
        }
        let version: Option<String> = self
            .call("net_version", json!([]), STATUS_TIMEOUT)
            .await
            .map_err(|e| anyhow!("fetch network id: {e:#}"))?;
        let version = version.unwrap_or_default();
        let network_id: u64 = version
            .parse()
            .map_err(|_| anyhow!("fetch network id: invalid net_version result {version:?}"))?;
        let spec = match self.chain.get() {
            Some(chain) => chain.as_ref(),
            None => chain_spec(network_id)
                .ok_or_else(|| anyhow!("unsupported bootstrap RPC network id: {network_id}"))?,
        };
        let head: Header = self
            .call("eth_getBlockByNumber", json!(["latest", false]), STATUS_TIMEOUT)
            .await
            .map_err(|e| anyhow!("fetch latest header: {e:#}"))?
            .ok_or_else(|| anyhow!("fetch latest header: not found"))?;
        let fork_head = Head {
            number: head.number,
            timestamp: head.timestamp,
            ..Head::default()
        };
        let eth_config: Option<EthConfig> = match self.call("eth_config", json!([]), STATUS_TIMEOUT).await {
            Err(e) if e.is::<RpcError>() => None,
            config => config.map_err(|e| anyhow!("fetch eth_config: {e:#}"))?,
        };
        let (fork_id, filter) = match eth_config {
            Some(config) => eth_config_fork(spec, fork_head, &config)?,
            None => (spec.fork_id(&fork_head), spec.fork_filter(fork_head)),
        };
        let snapshot = Snapshot {
            network_id,
            genesis: spec.genesis_hash(),
            terminal_total_difficulty: spec.fork(EthereumHardfork::Paris).ttd().unwrap_or_default(),
            head_number: head.number,
            head_hash: head.hash_slow(),
            fork_id,
            filter,
            expires_at: Instant::now() + STATUS_TTL,
        };
        *cache = Some(snapshot.clone());
        Ok(snapshot)
    }

    /// The fork hashes the node's `eth_config` reports for its current, next and last forks, as
    /// `0x`-prefixed hex, current first, or `None` when the node does not serve `eth_config`.
    pub async fn eth_config_fork_hashes(&self) -> Result<Option<Vec<String>>> {
        let config: Option<EthConfig> = match self.call("eth_config", json!([]), STATUS_TIMEOUT).await {
            Err(e) if e.is::<RpcError>() => return Ok(None),
            config => config.map_err(|e| anyhow!("fetch eth_config: {e:#}"))?,
        };
        let Some(config) = config else {
            return Ok(None);
        };
        let mut hashes: Vec<String> = Vec::new();
        for fork in std::iter::once(&config.current)
            .chain(&config.next)
            .chain(&config.last)
        {
            let hash = format!("0x{}", hex::encode(fork_hash(fork)?.0));
            if !hashes.contains(&hash) {
                hashes.push(hash);
            }
        }
        Ok(Some(hashes))
    }

    /// Builds our Status for `version` from the chain head, rejecting a peer
    /// whose Status is incompatible with the bootstrap chain.
    pub async fn status(&self, version: EthVersion, peer: Option<&StatusMessage>) -> Result<StatusMessage> {
        let snapshot = self.current_status().await?;
        if let Some(peer) = peer {
            validate_peer_status(peer, &snapshot)?;
        }
        let chain = Chain::from_id(snapshot.network_id);
        Ok(match version {
            EthVersion::Eth68 => StatusMessage::Legacy(Status {
                version,
                chain,
                total_difficulty: snapshot.terminal_total_difficulty,
                blockhash: snapshot.head_hash,
                genesis: snapshot.genesis,
                forkid: snapshot.fork_id,
            }),
            EthVersion::Eth69 | EthVersion::Eth70 => StatusMessage::Eth69(StatusEth69 {
                version,
                chain,
                genesis: snapshot.genesis,
                forkid: snapshot.fork_id,
                earliest: 0,
                latest: snapshot.head_number,
                blockhash: snapshot.head_hash,
            }),
            other => bail!("unsupported eth protocol version: {}", other as u8),
        })
    }

    pub async fn headers(&self, request: &GetBlockHeaders) -> Result<Vec<Header>> {
        if request.limit == 0 {
            return Ok(Vec::new());
        }
        let amount = request.limit.min(MAX_HEADERS);
        let deadline = tokio::time::Instant::now() + HEADERS_TIMEOUT;
        let remaining = || deadline.saturating_duration_since(tokio::time::Instant::now());
        let Some(origin) = self.header(request.start_block, remaining()).await? else {
            return Ok(Vec::new());
        };
        let step = u64::from(request.skip) + 1;
        let mut headers = vec![origin];
        while (headers.len() as u64) < amount {
            let current = headers.last().map_or(0, |h| h.number);
            let next = if request.direction.is_falling() {
                let Some(next) = current.checked_sub(step) else {
                    break;
                };
                next
            } else {
                let Some(next) = current.checked_add(step) else {
                    break;
                };
                next
            };
            match self.header(BlockHashOrNumber::Number(next), remaining()).await? {
                Some(header) => headers.push(header),
                None => break,
            }
        }
        Ok(headers)
    }

    pub async fn bodies(&self, hashes: &[B256]) -> Result<Vec<BlockBody<BroadcastTransaction>>> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct RpcBlock {
            #[serde(rename = "sha3Uncles")]
            ommers_hash: B256,
            transactions_root: B256,
            withdrawals_root: Option<B256>,
            transactions: Vec<BroadcastTransaction>,
            #[serde(default)]
            uncles: Vec<B256>,
            withdrawals: Option<Vec<Withdrawal>>,
        }
        let deadline = tokio::time::Instant::now() + BODIES_TIMEOUT;
        let remaining = || deadline.saturating_duration_since(tokio::time::Instant::now());
        let mut bodies = Vec::new();
        for hash in hashes.iter().take(MAX_BODIES) {
            let block: Option<RpcBlock> = self
                .call("eth_getBlockByHash", json!([hash, true]), remaining())
                .await?;
            let Some(block) = block else {
                continue;
            };
            check_body_matches_header(
                block.ommers_hash,
                block.uncles.len(),
                block.transactions_root,
                block.transactions.len(),
                block.withdrawals_root,
                block.withdrawals.as_ref().map_or(0, Vec::len),
            )?;
            let mut ommers = Vec::with_capacity(block.uncles.len());
            for index in 0..block.uncles.len() {
                let uncle: Option<Header> = self
                    .call(
                        "eth_getUncleByBlockHashAndIndex",
                        json!([hash, U64::from(index)]),
                        remaining(),
                    )
                    .await?;
                ommers.push(
                    uncle.ok_or_else(|| anyhow!("got null header for uncle {index} of block {hash:x}"))?,
                );
            }
            bodies.push(BlockBody {
                transactions: block.transactions,
                ommers,
                withdrawals: block.withdrawals.map(Withdrawals::new),
            });
        }
        Ok(bodies)
    }

    pub async fn receipts(
        &self,
        hashes: &[B256],
        first_block_receipt_index: u64,
    ) -> Result<Vec<Vec<WireReceipt>>> {
        let deadline = tokio::time::Instant::now() + BODIES_TIMEOUT;
        let remaining = || deadline.saturating_duration_since(tokio::time::Instant::now());
        let mut receipts = Vec::new();
        for (index, hash) in hashes.iter().take(MAX_RECEIPTS).enumerate() {
            let block: Option<Vec<RpcReceipt>> = self
                .call("eth_getBlockReceipts", json!([{"blockHash": hash}]), remaining())
                .await?;
            let Some(mut block) = block else {
                continue;
            };
            if index == 0 && first_block_receipt_index > 0 {
                let skip = usize::try_from(first_block_receipt_index).unwrap_or(usize::MAX);
                block = block.split_off(skip.min(block.len()));
            }
            receipts.push(block.into_iter().map(WireReceipt::from).collect());
        }
        Ok(receipts)
    }
}

#[derive(Debug, Deserialize)]
struct RpcError {
    message: String,
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RpcError {}

fn post_error(url: &str, e: reqwest::Error) -> String {
    let url = xatu_common::redact::origin(url);
    if e.is_timeout() {
        return format!("Post \"{url}\": context deadline exceeded");
    }
    let mut source = std::error::Error::source(&e);
    while let Some(err) = source {
        if let Some(io) = err.downcast_ref::<std::io::Error>()
            && e.is_connect()
            && let Some(target) = e.url()
        {
            let host = target.host_str().unwrap_or_default();
            let port = target.port_or_known_default().unwrap_or_default();
            let text = io.to_string();
            let text = text.split(" (os error").next().unwrap_or(&text).to_lowercase();
            return format!("Post \"{url}\": dial tcp {host}:{port}: connect: {text}");
        }
        source = err.source();
    }
    format!("Post \"{url}\": {}", e.without_url())
}

fn check_body_matches_header(
    ommers_hash: B256,
    ommers: usize,
    transactions_root: B256,
    transactions: usize,
    withdrawals_root: Option<B256>,
    withdrawals: usize,
) -> Result<()> {
    if ommers_hash == EMPTY_OMMER_ROOT_HASH && ommers > 0 {
        bail!("server returned non-empty uncle list but block header indicates no uncles");
    }
    if ommers_hash != EMPTY_OMMER_ROOT_HASH && ommers == 0 {
        bail!("server returned empty uncle list but block header indicates uncles");
    }
    if transactions_root == EMPTY_ROOT_HASH && transactions > 0 {
        bail!("server returned non-empty transaction list but block header indicates no transactions");
    }
    if transactions_root != EMPTY_ROOT_HASH && transactions == 0 {
        bail!("server returned empty transaction list but block header indicates transactions");
    }
    let empty_withdrawals = withdrawals_root.is_none_or(|root| root == EMPTY_ROOT_HASH);
    if empty_withdrawals && withdrawals > 0 {
        bail!("server returned non-empty withdrawal list but block header indicates no withdrawals");
    }
    if !empty_withdrawals && withdrawals == 0 {
        bail!("server returned empty withdrawal list but block header indicates withdrawals");
    }
    Ok(())
}

fn validate_peer_status(peer: &StatusMessage, snapshot: &Snapshot) -> Result<()> {
    let network_id = match peer {
        StatusMessage::Legacy(s) => s.chain.id(),
        StatusMessage::Eth69(s) => s.chain.id(),
    };
    if network_id != snapshot.network_id {
        bail!(
            "peer network id {network_id} does not match bootstrap RPC network id {}",
            snapshot.network_id
        );
    }
    let genesis = peer.genesis();
    if genesis != snapshot.genesis {
        bail!(
            "peer genesis {} does not match bootstrap genesis {}",
            hex::encode(genesis),
            hex::encode(snapshot.genesis)
        );
    }
    let fork = peer.forkid();
    snapshot.filter.validate(fork).map_err(|e| {
        let reason = match e {
            ValidationError::RemoteStale { .. } => "remote needs update",
            ValidationError::LocalIncompatibleOrStale { .. } => "local incompatible or needs update",
        };
        anyhow!(
            "peer fork id 0x{}/{} is incompatible with bootstrap fork id 0x{}/{}: {reason}",
            hex::encode(fork.hash.0),
            fork.next,
            hex::encode(snapshot.fork_id.hash.0),
            snapshot.fork_id.next
        )
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RpcReceipt {
    #[serde(rename = "type", default)]
    ty: U8,
    #[serde(default)]
    root: Option<Bytes>,
    #[serde(default)]
    status: Option<U64>,
    cumulative_gas_used: U64,
    logs: Vec<RpcLog>,
}

#[derive(Deserialize)]
struct RpcLog {
    address: Address,
    topics: Vec<B256>,
    data: Bytes,
}

/// A receipt in the eth/69 wire format go-ethereum sends: `[tx-type,
/// post-state-or-status, cumulative-gas-used, logs]`.
pub struct WireReceipt {
    ty: u8,
    post_state_or_status: Bytes,
    cumulative_gas_used: u64,
    logs: Vec<Log>,
}

impl From<RpcReceipt> for WireReceipt {
    fn from(r: RpcReceipt) -> Self {
        let post_state_or_status = r.root.unwrap_or_else(|| {
            let status = r.status.unwrap_or_default().to::<u64>();
            if status == 0 {
                Bytes::new()
            } else {
                Bytes::copy_from_slice(&status.to_be_bytes()[status.leading_zeros() as usize / 8..])
            }
        });
        Self {
            ty: r.ty.to::<u8>(),
            post_state_or_status,
            cumulative_gas_used: r.cumulative_gas_used.to(),
            logs: r
                .logs
                .into_iter()
                .map(|l| Log {
                    address: l.address,
                    data: LogData::new_unchecked(l.topics, l.data),
                })
                .collect(),
        }
    }
}

impl WireReceipt {
    fn payload_length(&self) -> usize {
        self.ty.length()
            + self.post_state_or_status.length()
            + self.cumulative_gas_used.length()
            + self.logs.length()
    }
}

impl Encodable for WireReceipt {
    fn encode(&self, out: &mut dyn BufMut) {
        alloy_rlp::Header {
            list: true,
            payload_length: self.payload_length(),
        }
        .encode(out);
        self.ty.encode(out);
        self.post_state_or_status.encode(out);
        self.cumulative_gas_used.encode(out);
        self.logs.encode(out);
    }

    fn length(&self) -> usize {
        let payload = self.payload_length();
        payload + alloy_rlp::length_of_length(payload)
    }
}

/// The devp2p Hello for the node `id`: `client_version`, eth/70, eth/69 and
/// eth/68, and no listening port.
pub fn hello(id: B512, client_version: &str) -> HelloMessageWithProtocols {
    HelloMessageWithProtocols::builder(id)
        .client_version(client_version)
        .protocols([
            Protocol::eth(EthVersion::Eth70),
            Protocol::eth(EthVersion::Eth69),
            Protocol::eth(EthVersion::Eth68),
        ])
        .port(0)
        .build()
}

/// go-ethereum's wording of a devp2p disconnect reason, which reth's `Display`
/// words differently.
pub fn disconnect_reason(reason: DisconnectReason) -> &'static str {
    match reason {
        DisconnectReason::DisconnectRequested => "disconnect requested",
        DisconnectReason::TcpSubsystemError => "network error",
        DisconnectReason::ProtocolBreach => "breach of protocol",
        DisconnectReason::UselessPeer => "useless peer",
        DisconnectReason::TooManyPeers => "too many peers",
        DisconnectReason::AlreadyConnected => "already connected",
        DisconnectReason::IncompatibleP2PProtocolVersion => "incompatible p2p protocol version",
        DisconnectReason::NullNodeIdentity => "invalid node identity",
        DisconnectReason::ClientQuitting => "client quitting",
        DisconnectReason::UnexpectedHandshakeIdentity => "unexpected identity",
        DisconnectReason::ConnectedToSelf => "connected to self",
        DisconnectReason::PingTimeout => "read timeout",
        DisconnectReason::SubprotocolSpecific => "subprotocol error",
    }
}

#[cfg(test)]
mod tests {
    use alloy_primitives::b256;

    use super::*;

    const HOODI_GENESIS: B256 = b256!("0xbbe312868b376a3001692a646dd2d7d1e4406380dfd86b98aa8a34d1557c971b");
    const HOODI_BPO1: u64 = 1_762_365_720;
    const HOODI_BPO2: u64 = 1_762_955_544;
    const HOODI_AMSTERDAM: u64 = 1_797_361_944;

    #[test]
    fn hello_advertises_eth_68_to_70_without_listen_port() {
        let hello = hello(B512::ZERO, "xatu/test");
        let msg = hello.message();
        assert_eq!(msg.port, 0);
        let versions: Vec<u8> = msg.capabilities.iter().map(|c| c.version as u8).collect();
        assert_eq!(versions, vec![70, 69, 68]);
    }

    #[test]
    fn disconnect_reasons_use_geth_wording() {
        assert_eq!(
            disconnect_reason(DisconnectReason::TooManyPeers),
            "too many peers"
        );
        assert_eq!(
            disconnect_reason(DisconnectReason::ClientQuitting),
            "client quitting"
        );
    }

    #[test]
    fn chain_spec_fork_ids() {
        let cases = [
            (1, 0, 0, "fc64ec04", 1_150_000),
            (1, 15_537_394, 1_663_224_179, "f0afd0e3", 1_681_338_455),
            (1, 23_000_000, 1_760_000_000, "c376cf8b", 1_764_798_551),
            (1, 24_000_000, 1_765_000_000, "5167e2a6", 1_765_290_071),
            (1, 24_000_000, 1_800_000_000, "07c9462e", 0),
            (1, 9_500_000, 1_765_000_000, "e029e991", 12_244_000),
            (11_155_111, 0, 0, "fe3366e7", 1_735_371),
            (11_155_111, 24_000_000, 1_765_000_000, "268956b6", 1_791_294_816),
            (11_155_111, 24_000_000, 1_800_000_000, "6c1d9423", 0),
            (560_048, 0, 0, "bef71d30", 1_742_999_832),
            (560_048, 23_000_000, 1_760_000_000, "0929e24e", 1_761_677_592),
            (560_048, 24_000_000, 1_795_000_000, "23aa1351", HOODI_AMSTERDAM),
            (560_048, 2_000_000, HOODI_AMSTERDAM, "3ae0b2e6", 0),
        ];
        for (id, number, timestamp, hash, next) in cases {
            let spec = chain_spec(id).unwrap_or_else(|| unreachable!());
            let fork = spec.fork_id(&Head {
                number,
                timestamp,
                ..Head::default()
            });
            assert_eq!(
                (hex::encode(fork.hash.0), fork.next),
                (hash.to_string(), next),
                "{id} {number} {timestamp}"
            );
        }
    }

    async fn rpc_node(
        network_id: u64,
        number: u64,
        timestamp: u64,
        eth_config: Option<Value>,
    ) -> Arc<Bootstrap> {
        use axum::{Json, Router, routing::post};
        let head = serde_json::to_value(Header {
            number,
            timestamp,
            ..Header::default()
        })
        .unwrap();
        let app = Router::new().route(
            "/",
            post(move |Json(req): Json<Value>| async move {
                let result = match (req["method"].as_str(), &eth_config) {
                    (Some("net_version"), _) => json!(network_id.to_string()),
                    (Some("eth_getBlockByNumber"), _) => head,
                    (Some("eth_config"), Some(config)) => config.clone(),
                    (method, _) => {
                        return Json(json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "error": {
                                "code": -32601,
                                "message": format!("the method {} does not exist/is not available", method.unwrap_or_default()),
                            },
                        }));
                    }
                };
                Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": result}))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await });
        Bootstrap::shared(&format!("http://{addr}")).unwrap()
    }

    fn fork_config(activation_time: u64, fork_id: &str) -> Value {
        json!({
            "activationTime": activation_time,
            "blobSchedule": {"baseFeeUpdateFraction": 11_684_671, "max": 21, "target": 14},
            "chainId": "0x88bb0",
            "forkId": fork_id,
            "precompiles": {"ECREC": "0x0000000000000000000000000000000000000001"},
            "systemContracts": {"BEACON_ROOTS_ADDRESS": "0x000f3df6d732807ef1319fb7b8bb8522d0beac02"},
        })
    }

    fn legacy(status: StatusMessage) -> Status {
        let StatusMessage::Legacy(status) = status else {
            unreachable!("eth/68 status");
        };
        status
    }

    fn advertised(status: &StatusMessage) -> (String, u64) {
        let fork = status.forkid();
        (hex::encode(fork.hash.0), fork.next)
    }

    fn hoodi_peer(hash: ForkHash, next: u64) -> StatusMessage {
        StatusMessage::Eth69(StatusEth69 {
            version: EthVersion::Eth69,
            chain: Chain::from_id(560_048),
            genesis: HOODI_GENESIS,
            forkid: ForkId { hash, next },
            earliest: 0,
            latest: 0,
            blockhash: B256::ZERO,
        })
    }

    async fn peer_error(node: &Bootstrap, peer: &StatusMessage) -> Option<String> {
        node.status(EthVersion::Eth69, Some(peer))
            .await
            .err()
            .map(|e| e.to_string())
    }

    #[tokio::test]
    async fn status_follows_the_bootstrap_eth_config() {
        let bpo2 = ForkHash([0x23, 0xaa, 0x13, 0x51]);
        let amsterdam = ForkHash([0x3a, 0xe0, 0xb2, 0xe6]);
        let hoodi = rpc_node(
            560_048,
            2_000_000,
            1_795_000_000,
            Some(json!({
                "current": fork_config(HOODI_BPO2, "0x23aa1351"),
                "next": fork_config(HOODI_AMSTERDAM, "0x3ae0b2e6"),
                "last": fork_config(HOODI_AMSTERDAM, "0x3ae0b2e6"),
            })),
        )
        .await;
        let status = hoodi.status(EthVersion::Eth69, None).await.unwrap();
        assert_eq!(advertised(&status), ("23aa1351".to_string(), HOODI_AMSTERDAM));

        let bpo1 = HOODI.fork_id(&Head {
            timestamp: HOODI_BPO1,
            ..Head::default()
        });
        assert_eq!(bpo1.next, HOODI_BPO2);
        for compatible in [
            hoodi_peer(bpo2, HOODI_AMSTERDAM),
            hoodi_peer(bpo2, 0),
            hoodi_peer(amsterdam, 0),
            hoodi_peer(bpo1.hash, HOODI_BPO2),
        ] {
            assert_eq!(
                peer_error(&hoodi, &compatible).await,
                None,
                "{:?}",
                compatible.forkid()
            );
        }
        assert_eq!(
            peer_error(&hoodi, &hoodi_peer(ForkHash([0x3d, 0x06, 0x8b, 0x59]), 0))
                .await
                .as_deref(),
            Some(
                "peer fork id 0x3d068b59/0 is incompatible with bootstrap fork id 0x23aa1351/1797361944: local incompatible or needs update"
            )
        );
        assert_eq!(
            peer_error(&hoodi, &hoodi_peer(bpo1.hash, 1_793_036_568))
                .await
                .as_deref(),
            Some(&*format!(
                "peer fork id 0x{}/1793036568 is incompatible with bootstrap fork id 0x23aa1351/1797361944: remote needs update",
                hex::encode(bpo1.hash.0)
            ))
        );
        assert_eq!(
            peer_error(&hoodi, &hoodi_peer(bpo2, 1_794_000_000))
                .await
                .as_deref(),
            Some(
                "peer fork id 0x23aa1351/1794000000 is incompatible with bootstrap fork id 0x23aa1351/1797361944: local incompatible or needs update"
            )
        );
    }

    #[tokio::test]
    async fn status_follows_a_fork_the_chain_spec_does_not_schedule() {
        let rescheduled = 1_799_000_000;
        let bpo2 = ForkHash([0x23, 0xaa, 0x13, 0x51]);
        let amsterdam = bpo2 + rescheduled;
        let hoodi = rpc_node(
            560_048,
            2_100_000,
            1_799_500_000,
            Some(json!({
                "current": fork_config(rescheduled, &format!("0x{}", hex::encode(amsterdam.0))),
                "next": null,
                "last": null,
            })),
        )
        .await;
        let status = hoodi.status(EthVersion::Eth69, None).await.unwrap();
        assert_eq!(advertised(&status), (hex::encode(amsterdam.0), 0));
        assert_eq!(peer_error(&hoodi, &hoodi_peer(amsterdam, 0)).await, None);
        assert_eq!(peer_error(&hoodi, &hoodi_peer(bpo2, rescheduled)).await, None);
        assert_eq!(
            peer_error(&hoodi, &hoodi_peer(bpo2, HOODI_AMSTERDAM))
                .await
                .as_deref(),
            Some(&*format!(
                "peer fork id 0x23aa1351/1797361944 is incompatible with bootstrap fork id 0x{}/0: remote needs update",
                hex::encode(amsterdam.0)
            ))
        );
    }

    #[tokio::test]
    async fn status_reads_only_the_fork_fields_of_eth_config() {
        let hoodi = rpc_node(
            560_048,
            2_000_000,
            1_795_000_000,
            Some(json!({
                "current": {"activationTime": HOODI_BPO2, "forkId": "0x23aa1351"},
                "next": {"activationTime": HOODI_AMSTERDAM, "forkId": "0x3ae0b2e6"},
            })),
        )
        .await;
        let status = hoodi.status(EthVersion::Eth69, None).await.unwrap();
        assert_eq!(advertised(&status), ("23aa1351".to_string(), HOODI_AMSTERDAM));
    }

    #[tokio::test]
    async fn status_falls_back_to_the_chain_spec_without_eth_config() {
        let mainnet = rpc_node(1, 24_000_000, 1_765_000_000, None).await;
        let status = legacy(mainnet.status(EthVersion::Eth68, None).await.unwrap());
        assert_eq!(
            (
                status.genesis,
                status.total_difficulty,
                hex::encode(status.forkid.hash.0),
                status.forkid.next
            ),
            (
                b256!("0xd4e56740f876aef8c010b86a40d5f56745a118d0906a34e69aec8c0db1cb8fa3"),
                U256::from(58_750_000_000_000_000_000_000u128),
                "5167e2a6".to_string(),
                1_765_290_071
            )
        );
        let sepolia = rpc_node(11_155_111, 24_000_000, 1_765_000_000, None).await;
        let status = legacy(sepolia.status(EthVersion::Eth68, None).await.unwrap());
        assert_eq!(
            (status.genesis, status.total_difficulty),
            (
                b256!("0x25a5cc106eea7138acab33231d7160d69cb777ee0c2c553fcddf5138993e6dd9"),
                U256::from(17_000_000_000_000_000u128)
            )
        );

        let hoodi = rpc_node(560_048, 2_000_000, 1_795_000_000, None).await;
        let status = legacy(hoodi.status(EthVersion::Eth68, None).await.unwrap());
        assert_eq!(
            (
                status.genesis,
                status.total_difficulty,
                hex::encode(status.forkid.hash.0),
                status.forkid.next
            ),
            (HOODI_GENESIS, U256::ZERO, "23aa1351".to_string(), HOODI_AMSTERDAM)
        );
        let bpo2 = ForkHash([0x23, 0xaa, 0x13, 0x51]);
        assert_eq!(peer_error(&hoodi, &hoodi_peer(bpo2, HOODI_AMSTERDAM)).await, None);
        assert_eq!(
            peer_error(&hoodi, &hoodi_peer(ForkHash([0x3d, 0x06, 0x8b, 0x59]), 0))
                .await
                .as_deref(),
            Some(
                "peer fork id 0x3d068b59/0 is incompatible with bootstrap fork id 0x23aa1351/1797361944: local incompatible or needs update"
            )
        );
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

    async fn status_error(port: u16) -> String {
        let url = format!("http://USERSECRET:PASSSECRET@127.0.0.1:{port}/PATHSECRET?apikey=QUERYSECRET");
        let Err(e) = Bootstrap::shared(&url).unwrap().current_status().await else {
            unreachable!("status from {url}");
        };
        let err = format!("{e:#}");
        for secret in ["USERSECRET", "PASSSECRET", "PATHSECRET", "QUERYSECRET"] {
            assert!(!err.contains(secret), "{secret} in {err}");
        }
        err
    }

    #[tokio::test]
    async fn rpc_errors_name_only_the_endpoint_origin() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let refused = closed.local_addr().unwrap().port();
        drop(closed);
        assert_eq!(
            status_error(refused).await,
            format!(
                "fetch network id: Post \"http://127.0.0.1:{refused}\": dial tcp 127.0.0.1:{refused}: connect: connection refused"
            )
        );
        let dropped = serve(b"").await;
        let err = status_error(dropped).await;
        assert!(
            err.starts_with(&format!(
                "fetch network id: Post \"http://127.0.0.1:{dropped}\": "
            )),
            "{err}"
        );
        let truncated = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{").await;
        let err = status_error(truncated).await;
        assert!(
            err.starts_with("fetch network id: error decoding response body"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn a_receipt_type_wider_than_a_byte_is_an_error() {
        let port = serve(
            b"HTTP/1.1 200 OK\r\nContent-Length: 103\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":[{\"type\":\"0x100\",\"status\":\"0x1\",\"cumulativeGasUsed\":\"0x1\",\"logs\":[]}]}",
        )
        .await;
        let bootstrap = Bootstrap::shared(&format!("http://127.0.0.1:{port}")).unwrap();
        assert!(bootstrap.receipts(&[B256::ZERO], 0).await.is_err());
    }

    #[test]
    fn receipts_use_the_eth69_wire_format() {
        let json = r#"[{"type":"0x2","status":"0x1","cumulativeGasUsed":"0x5208","logs":[{"address":"0x0000000000000000000000000000000000000001","topics":["0x0000000000000000000000000000000000000000000000000000000000000002"],"data":"0x03","blockHash":"0x00"}],"logsBloom":"0x00"},{"type":"0x0","status":"0x0","cumulativeGasUsed":"0x1","logs":[]}]"#;
        let receipts: Vec<RpcReceipt> = serde_json::from_str(json).unwrap_or_else(|e| unreachable!("{e}"));
        let wire: Vec<WireReceipt> = receipts.into_iter().map(WireReceipt::from).collect();
        let mut out = Vec::new();
        wire.encode(&mut out);
        assert_eq!(
            hex::encode(&out),
            "f848f8410201825208f83af838940000000000000000000000000000000000000001e1a0000000000000000000000000000000000000000000000000000000000000000203c4808001c0"
        );
    }

    #[test]
    fn block_transactions_decode_from_rpc_json() {
        let json = r#"{"blockHash":"0x1","blockNumber":"0x1","from":"0x8a8eafb1cf62bfbeb1741769dae1a9dd47996192","gas":"0x5208","gasPrice":"0x4a817c800","hash":"0x33469b22e9f636356c4160a87eb19df52b7412e8eac32a4a55ffe88ea8350788","input":"0x","nonce":"0x9","to":"0x3535353535353535353535353535353535353535","transactionIndex":"0x0","value":"0xde0b6b3a7640000","type":"0x0","chainId":"0x1","v":"0x25","r":"0x28ef61340bd939bc2195fe537567866003e1a15d3c71ff63e1590620aa636276","s":"0x67cbe9d8997f761aecb703304b3800ccf555c9f3dc64214b297fb1966a3b6d83"}"#;
        let tx: BroadcastTransaction = serde_json::from_str(json).unwrap_or_else(|e| unreachable!("{e}"));
        let mut out = Vec::new();
        tx.encode(&mut out);
        assert_eq!(
            hex::encode(&out),
            "f86c098504a817c800825208943535353535353535353535353535353535353535880de0b6b3a76400008025a028ef61340bd939bc2195fe537567866003e1a15d3c71ff63e1590620aa636276a067cbe9d8997f761aecb703304b3800ccf555c9f3dc64214b297fb1966a3b6d83"
        );
    }
}
