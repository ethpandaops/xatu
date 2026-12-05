use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::SystemTime,
};

use alloy_primitives::{Address, U256};
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value};

use super::{
    client::Client,
    tx::{decode_big, decode_uint64, hex_number},
};

pub(crate) const REASON_REPLACED: &str = "replaced";
pub(crate) const REASON_NONCE_CONSUMED: &str = "nonce_consumed";
pub(crate) const REASON_DROPPED: &str = "dropped";

const INCLUDED_BLOCK_WINDOW: u64 = 64;
const MAX_BLOCKS_PER_POLL: u64 = INCLUDED_BLOCK_WINDOW;
const RPC_BATCH_SIZE: usize = 100;
const COMPONENT: &str = "execution/pool_tracker";

#[derive(Debug, Clone)]
pub(crate) struct PoolTx {
    pub(crate) hash: String,
    pub(crate) from: Address,
    pub(crate) to: Option<Address>,
    pub(crate) nonce: u64,
    pub(crate) ty: u8,
    pub(crate) gas: u64,
    pub(crate) gas_tip_cap: U256,
    pub(crate) gas_fee_cap: U256,
    pub(crate) blob_gas_fee_cap: Option<U256>,
    pub(crate) pool: &'static str,
    pub(crate) first_seen: SystemTime,
    pub(crate) last_seen: SystemTime,
}

#[derive(Debug, Clone)]
pub(crate) struct RemovedTx {
    pub(crate) tx: PoolTx,
    pub(crate) reason: &'static str,
    pub(crate) replacement: Option<PoolTx>,
    pub(crate) account_nonce: Option<u64>,
    pub(crate) detected_at: SystemTime,
}

fn hex_uint(fields: &Map<String, Value>, key: &str) -> Result<u64> {
    match fields.get(key).and_then(Value::as_str) {
        None => Ok(0),
        Some(raw) => decode_uint64(raw).map_err(|e| anyhow!("{key}: {e}")),
    }
}

fn hex_big(fields: &Map<String, Value>, key: &str) -> Option<U256> {
    fields
        .get(key)
        .and_then(Value::as_str)
        .and_then(|raw| decode_big(raw).ok())
}

fn parse_pool_tx(fields: &Map<String, Value>) -> Result<PoolTx> {
    let hash = fields.get("hash").and_then(Value::as_str).unwrap_or_default();
    let from = fields.get("from").and_then(Value::as_str).unwrap_or_default();
    let (Ok(from), 66) = (from.parse::<Address>(), hash.len()) else {
        bail!("transaction without hash or sender");
    };
    let nonce = hex_uint(fields, "nonce")?;
    let gas = hex_uint(fields, "gas")?;
    let ty = hex_uint(fields, "type")?;
    let to = fields
        .get("to")
        .and_then(Value::as_str)
        .and_then(|to| to.parse().ok());
    let gas_price = hex_big(fields, "gasPrice");
    Ok(PoolTx {
        hash: hash.to_lowercase(),
        from,
        to,
        nonce,
        ty: ty as u8,
        gas,
        gas_tip_cap: hex_big(fields, "maxPriorityFeePerGas")
            .or(gas_price)
            .unwrap_or_default(),
        gas_fee_cap: hex_big(fields, "maxFeePerGas").or(gas_price).unwrap_or_default(),
        blob_gas_fee_cap: hex_big(fields, "maxFeePerBlobGas"),
        pool: "",
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
    })
}

fn parse_snapshot(
    content: &Map<String, Value>,
    previous: Option<&HashMap<String, PoolTx>>,
    now: SystemTime,
) -> HashMap<String, PoolTx> {
    let mut snapshot = HashMap::with_capacity(previous.map_or(0, HashMap::len));
    for section in ["pending", "queued"] {
        let Some(accounts) = content.get(section).and_then(Value::as_object) else {
            continue;
        };
        for account in accounts.values() {
            let Some(txs) = account.as_object() else {
                continue;
            };
            for raw in txs.values() {
                let Some(fields) = raw.as_object() else {
                    continue;
                };
                let Ok(mut tx) = parse_pool_tx(fields) else {
                    continue;
                };
                tx.pool = section;
                tx.first_seen = previous
                    .and_then(|p| p.get(&tx.hash))
                    .map_or(now, |p| p.first_seen);
                tx.last_seen = now;
                snapshot.insert(tx.hash.clone(), tx);
            }
        }
    }
    snapshot
}

#[derive(serde::Deserialize)]
struct BlockTxs {
    #[serde(default)]
    transactions: Option<Vec<String>>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct MinedTx {
    #[serde(default)]
    block_number: Option<String>,
}

fn quantity(raw: &serde_json::value::RawValue) -> Result<u64> {
    let s: String = serde_json::from_str(raw.get())?;
    Ok(hex_number(&s, 64)?.to::<u64>())
}

pub(crate) struct PoolTracker {
    client: Arc<Client>,
    txs: Option<HashMap<String, PoolTx>>,
    included: HashMap<String, u64>,
    last_block: u64,
    unreachable_at_snapshot: u64,
}

impl PoolTracker {
    pub(crate) fn new(client: Arc<Client>) -> Self {
        Self {
            client,
            txs: None,
            included: HashMap::new(),
            last_block: 0,
            unreachable_at_snapshot: 0,
        }
    }

    pub(crate) async fn update(
        &mut self,
        content: &Map<String, Value>,
        now: SystemTime,
    ) -> (Vec<RemovedTx>, Option<anyhow::Error>) {
        let unreachable = self.client.unreachable();
        let unreachable_since_snapshot = unreachable != self.unreachable_at_snapshot;
        let previous = self.txs.take();
        let current = parse_snapshot(content, previous.as_ref(), now);
        let latest = match self.latest_block().await {
            Ok(l) => l,
            Err(e) => {
                self.txs = previous;
                return (Vec::new(), Some(e));
            }
        };
        if self.last_block == 0 {
            self.last_block = latest - latest.min(2);
        }
        if latest > self.last_block + MAX_BLOCKS_PER_POLL {
            tracing::warn!(
                module = "sentry",
                component = COMPONENT,
                last_block = self.last_block,
                latest_block = latest,
                "Execution client jumped too many blocks between txpool snapshots, skipping removed transactions"
            );
            self.txs = Some(current);
            self.unreachable_at_snapshot = unreachable;
            self.last_block = latest;
            self.included.clear();
            return (Vec::new(), None);
        }
        if let Err(e) = self.fetch_included(self.last_block + 1, latest).await {
            self.txs = previous;
            return (Vec::new(), Some(e));
        }
        let Some(previous) = previous else {
            self.txs = Some(current);
            self.unreachable_at_snapshot = unreachable;
            return (Vec::new(), None);
        };
        if current.is_empty() && !previous.is_empty() {
            tracing::warn!(
                module = "sentry",
                component = COMPONENT,
                previous_txs = previous.len(),
                "Execution client txpool emptied, skipping removed transactions"
            );
            self.txs = Some(current);
            self.unreachable_at_snapshot = unreachable;
            return (Vec::new(), None);
        }
        let by_sender_nonce: HashMap<(Address, u64), &PoolTx> =
            current.values().map(|tx| ((tx.from, tx.nonce), tx)).collect();
        let mut removed = Vec::new();
        let mut needs_nonce = Vec::new();
        for (hash, tx) in &previous {
            if current.contains_key(hash) || self.included.contains_key(hash) {
                continue;
            }
            let mut r = RemovedTx {
                tx: tx.clone(),
                reason: "",
                replacement: None,
                account_nonce: None,
                detected_at: now,
            };
            if let Some(replacement) = by_sender_nonce.get(&(tx.from, tx.nonce)) {
                r.reason = REASON_REPLACED;
                r.replacement = Some((*replacement).clone());
                removed.push(r);
                continue;
            }
            needs_nonce.push(r);
        }
        let previous_len = previous.len();
        self.txs = Some(current);
        self.unreachable_at_snapshot = unreachable;
        if unreachable_since_snapshot && !needs_nonce.is_empty() {
            tracing::warn!(
                module = "sentry",
                component = COMPONENT,
                previous_txs = previous_len,
                gone_txs = needs_nonce.len(),
                "Execution client was unreachable since the previous txpool snapshot, assuming a restart and skipping removed transactions"
            );
            return (removed, None);
        }
        let (nonces, err) = self.account_nonces(&needs_nonce).await;
        if let Some(e) = err {
            return (removed, Some(e));
        }
        let mut consumed = Vec::new();
        for mut r in needs_nonce {
            let Some(&nonce) = nonces.get(&r.tx.from) else {
                continue;
            };
            r.account_nonce = Some(nonce);
            if nonce > r.tx.nonce {
                r.reason = REASON_NONCE_CONSUMED;
                consumed.push(r);
                continue;
            }
            r.reason = REASON_DROPPED;
            removed.push(r);
        }
        match self.mined_transactions(&consumed).await {
            Ok(mined) => {
                removed.extend(consumed.into_iter().filter(|r| !mined.contains(&r.tx.hash)));
                (removed, None)
            }
            Err(e) => (removed, Some(e)),
        }
    }

    async fn latest_block(&self) -> Result<u64> {
        let raw: Box<serde_json::value::RawValue> = self
            .client
            .call("eth_blockNumber", ())
            .await
            .map_err(|e| anyhow!("eth_blockNumber: {e}"))?;
        quantity(&raw).map_err(|e| anyhow!("eth_blockNumber: {e}"))
    }

    async fn fetch_included(&mut self, from: u64, to: u64) -> Result<()> {
        let mut start = from;
        while start <= to {
            let end = to.min(start + RPC_BATCH_SIZE as u64 - 1);
            let params: Vec<(String, bool)> = (start..=end).map(|n| (format!("{n:#x}"), false)).collect();
            let results = self
                .client
                .batch("eth_getBlockByNumber", &params)
                .await
                .map_err(|e| anyhow!("eth_getBlockByNumber batch: {e}"))?;
            for (i, result) in results.into_iter().enumerate() {
                let number = start + i as u64;
                let raw = result.map_err(|e| anyhow!("eth_getBlockByNumber {number}: {e}"))?;
                let block: Option<BlockTxs> = serde_json::from_str(raw.get())
                    .map_err(|e| anyhow!("eth_getBlockByNumber {number}: {e}"))?;
                let block = block.ok_or_else(|| anyhow!("eth_getBlockByNumber {number}: block not found"))?;
                for hash in block.transactions.unwrap_or_default() {
                    self.included.insert(hash.to_lowercase(), number);
                }
            }
            self.last_block = end;
            start = end + 1;
        }
        if self.last_block > INCLUDED_BLOCK_WINDOW {
            let floor = self.last_block - INCLUDED_BLOCK_WINDOW;
            self.included.retain(|_, block| *block >= floor);
        }
        Ok(())
    }

    async fn account_nonces(&self, txs: &[RemovedTx]) -> (HashMap<Address, u64>, Option<anyhow::Error>) {
        let mut seen = HashSet::new();
        let senders: Vec<Address> = txs
            .iter()
            .map(|r| r.tx.from)
            .filter(|a| seen.insert(*a))
            .collect();
        let mut nonces = HashMap::with_capacity(senders.len());
        for batch in senders.chunks(RPC_BATCH_SIZE) {
            let params: Vec<(Address, &str)> = batch.iter().map(|a| (*a, "latest")).collect();
            let results = match self.client.batch("eth_getTransactionCount", &params).await {
                Ok(r) => r,
                Err(e) => return (nonces, Some(anyhow!("eth_getTransactionCount batch: {e}"))),
            };
            for (sender, result) in batch.iter().zip(results) {
                if let Some(n) = result.ok().and_then(|raw| quantity(&raw).ok()) {
                    nonces.insert(*sender, n);
                }
            }
        }
        (nonces, None)
    }

    async fn mined_transactions(&self, txs: &[RemovedTx]) -> Result<HashSet<String>> {
        let mut mined = HashSet::new();
        for batch in txs.chunks(RPC_BATCH_SIZE) {
            let params: Vec<(&str,)> = batch.iter().map(|r| (r.tx.hash.as_str(),)).collect();
            let results = self
                .client
                .batch("eth_getTransactionByHash", &params)
                .await
                .map_err(|e| anyhow!("eth_getTransactionByHash batch: {e}"))?;
            for (r, result) in batch.iter().zip(results) {
                let decoded = result.and_then(|raw| {
                    let tx: Option<MinedTx> = serde_json::from_str(raw.get())?;
                    if let Some(n) = tx.as_ref().and_then(|t| t.block_number.as_deref()) {
                        hex_number(n, 64)?;
                    }
                    Ok(tx)
                });
                let tx = decoded.map_err(|e| anyhow!("eth_getTransactionByHash {}: {e}", r.tx.hash))?;
                if tx.is_some_and(|t| t.block_number.is_some()) {
                    mined.insert(r.tx.hash.clone());
                }
            }
        }
        Ok(mined)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use alloy_primitives::B256;
    use axum::response::IntoResponse;
    use serde_json::json;

    use super::*;
    use crate::config::ExecutionConfig;

    fn answer(req: &Value) -> Value {
        let params = &req["params"];
        let result = match req["method"].as_str().unwrap() {
            "eth_blockNumber" => json!("0x64"),
            "eth_getBlockByNumber" => match params[0].as_str().unwrap() {
                "0x64" => json!({"transactions": [hash(5)]}),
                _ => json!({"transactions": []}),
            },
            "eth_getTransactionCount" => {
                let nonces = [
                    ("0x0000000000000000000000000000000000000002", "0x5"),
                    ("0x0000000000000000000000000000000000000003", "0x3"),
                    ("0x0000000000000000000000000000000000000004", "0x8"),
                ];
                let sender = params[0].as_str().unwrap().to_lowercase();
                json!(
                    nonces
                        .iter()
                        .find(|(a, _)| *a == sender)
                        .map_or("0x0", |(_, n)| *n)
                )
            }
            "eth_getTransactionByHash" if params[0] == json!(hash(4)) => json!({"blockNumber": "0x63"}),
            "eth_getTransactionByHash" => json!({"blockNumber": null}),
            other => panic!("unexpected {other}"),
        };
        json!({"jsonrpc": "2.0", "id": req["id"], "result": result})
    }

    async fn rpc(
        axum::extract::State(down): axum::extract::State<Arc<AtomicBool>>,
        axum::Json(body): axum::Json<Value>,
    ) -> axum::response::Response {
        if down.load(Ordering::SeqCst) {
            return axum::http::StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        axum::Json(match body {
            Value::Array(reqs) => Value::Array(reqs.iter().map(answer).collect()),
            req => answer(&req),
        })
        .into_response()
    }

    async fn tracker(down: Arc<AtomicBool>) -> PoolTracker {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = axum::Router::new()
            .route("/", axum::routing::post(rpc))
            .with_state(down);
        tokio::spawn(async move { axum::serve(listener, app).await });
        let config = ExecutionConfig {
            rpc_address: format!("http://{addr}"),
            ..Default::default()
        };
        let client = Client::new(Arc::new(config), tokio_util::sync::CancellationToken::new())
            .await
            .unwrap();
        PoolTracker::new(client)
    }

    fn hash(n: u8) -> String {
        format!("0x{}", hex::encode(B256::with_last_byte(n)))
    }

    fn snapshot(txs: &[(&str, u8, u8, u64, &str)]) -> Map<String, Value> {
        let mut content = json!({"pending": {}, "queued": {}});
        for (section, h, sender, nonce, tip) in txs {
            let from = format!("0x{sender:040x}");
            content[section][&from][nonce.to_string()] = json!({
                "hash": hash(*h), "from": from, "nonce": format!("{nonce:#x}"), "type": "0x2",
                "gas": "0x5208", "maxPriorityFeePerGas": tip, "maxFeePerGas": "0x64",
            });
        }
        content.as_object().unwrap().clone()
    }

    #[tokio::test]
    async fn removed_transactions_are_classified() {
        let mut tracker = tracker(Arc::default()).await;
        let first = snapshot(&[
            ("pending", 1, 1, 1, "0x1"),
            ("pending", 2, 2, 5, "0x1"),
            ("pending", 3, 3, 2, "0x1"),
            ("queued", 4, 4, 7, "0x1"),
            ("pending", 5, 5, 3, "0x1"),
        ]);
        let (removed, err) = tracker.update(&first, SystemTime::now()).await;
        assert!(removed.is_empty() && err.is_none());
        let second = snapshot(&[("pending", 9, 1, 1, "0x2")]);
        let (removed, err) = tracker.update(&second, SystemTime::now()).await;
        assert!(err.is_none(), "{err:?}");
        let mut got: Vec<_> = removed
            .iter()
            .map(|r| {
                (
                    r.tx.hash.clone(),
                    r.reason,
                    r.account_nonce,
                    r.replacement.as_ref().map(|p| p.hash.clone()),
                )
            })
            .collect();
        got.sort();
        assert_eq!(
            got,
            vec![
                (hash(1), REASON_REPLACED, None, Some(hash(9))),
                (hash(2), REASON_DROPPED, Some(5), None),
                (hash(3), REASON_NONCE_CONSUMED, Some(3), None),
            ]
        );
    }

    fn pool(hashes: std::ops::Range<u8>) -> Map<String, Value> {
        let txs: Vec<_> = hashes.map(|h| ("pending", h, h, 1, "0x1")).collect();
        snapshot(&txs)
    }

    fn dropped(removed: &[RemovedTx]) -> usize {
        removed.iter().filter(|r| r.reason == REASON_DROPPED).count()
    }

    #[tokio::test(start_paused = true)]
    async fn most_of_a_fast_turnover_pool_dropping_out_between_polls_is_reported() {
        let mut tracker = tracker(Arc::default()).await;
        let (removed, err) = tracker.update(&pool(10..130), SystemTime::now()).await;
        assert!(removed.is_empty() && err.is_none());

        let (removed, err) = tracker.update(&pool(120..240), SystemTime::now()).await;

        assert!(err.is_none(), "{err:?}");
        assert_eq!(dropped(&removed), 110);
    }

    #[tokio::test(start_paused = true)]
    async fn transactions_gone_after_the_client_was_unreachable_are_not_reported_dropped() {
        let down = Arc::new(AtomicBool::new(false));
        let mut tracker = tracker(down.clone()).await;
        let (removed, err) = tracker.update(&pool(10..20), SystemTime::now()).await;
        assert!(removed.is_empty() && err.is_none());

        down.store(true, Ordering::SeqCst);
        let (_, err) = tracker.update(&pool(10..20), SystemTime::now()).await;
        assert!(err.is_some());
        down.store(false, Ordering::SeqCst);
        let (removed, err) = tracker.update(&pool(20..25), SystemTime::now()).await;
        assert!(removed.is_empty() && err.is_none(), "{removed:?} {err:?}");

        let (removed, err) = tracker.update(&pool(25..30), SystemTime::now()).await;
        assert!(err.is_none(), "{err:?}");
        assert_eq!(dropped(&removed), 5);
    }

    #[test]
    fn pool_transactions_parse() {
        let fields = serde_json::json!({
            "hash": "0xAB00000000000000000000000000000000000000000000000000000000000001",
            "from": "0x00000000000000000000000000000000000000bb",
            "to": "0x00000000000000000000000000000000000000aa",
            "nonce": "0x7",
            "type": "0x0",
            "gas": "0x5208",
            "gasPrice": "0x10",
        });
        let tx = parse_pool_tx(fields.as_object().unwrap()).unwrap();
        assert_eq!(
            tx.hash,
            "0xab00000000000000000000000000000000000000000000000000000000000001"
        );
        assert_eq!((tx.nonce, tx.gas, tx.ty), (7, 21000, 0));
        assert_eq!((tx.gas_tip_cap, tx.gas_fee_cap), (U256::from(16), U256::from(16)));
        assert!(tx.blob_gas_fee_cap.is_none());
        let bad = serde_json::json!({"hash": "0x01", "from": "0x00000000000000000000000000000000000000bb"});
        assert!(parse_pool_tx(bad.as_object().unwrap()).is_err());
        let bad_nonce = serde_json::json!({
            "hash": "0xab00000000000000000000000000000000000000000000000000000000000001",
            "from": "0x00000000000000000000000000000000000000bb",
            "nonce": "0x07",
        });
        assert!(parse_pool_tx(bad_nonce.as_object().unwrap()).is_err());
    }
}
