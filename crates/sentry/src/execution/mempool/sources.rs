use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};

use alloy_primitives::B256;
use anyhow::{Result, anyhow, bail};
use serde_json::{Map, Value, value::RawValue};
use xatu_common::duration;

use crate::sse::Backoff;

use super::{COMPONENT, MempoolWatcher};

pub(super) const SUB_NEW_PENDING: &str = "newPendingTransactions";
pub(super) const TXPOOL_CONTENT: &str = "txpool_content";
pub(super) const PENDING_TRANSACTIONS: &str = "eth_pendingTransactions";

impl MempoolWatcher {
    fn set_subscribed(&self, subscribed: bool) {
        self.subscribed.store(subscribed, Ordering::Relaxed);
        self.metrics.set_websocket_connected(subscribed);
    }

    pub(super) async fn run_subscription(self: Arc<Self>) {
        let mut backoff = Backoff::new(tokio::time::Instant::now().into_std());
        loop {
            if self.cancel.is_cancelled() {
                tracing::error!(
                    module = "sentry",
                    component = COMPONENT,
                    error = "context canceled",
                    "websocket subscription permanently failed"
                );
                return;
            }
            let err = match self.subscribe_once(&mut backoff).await {
                Ok(()) => anyhow!("context canceled"),
                Err(e) => e,
            };
            if self.cancel.is_cancelled() {
                tracing::error!(module = "sentry", component = COMPONENT, error = %err, "websocket subscription permanently failed");
                return;
            }
            let Some(next) = backoff.next(tokio::time::Instant::now().into_std()) else {
                tracing::error!(module = "sentry", component = COMPONENT, error = %err, "websocket subscription permanently failed");
                return;
            };
            tracing::error!(
                module = "sentry",
                component = COMPONENT,
                error = %err,
                next_attempt = next.as_nanos() as u64,
                topic = SUB_NEW_PENDING,
                "websocket subscription failed, will retry"
            );
            if !self.sleep(next).await {
                tracing::error!(
                    module = "sentry",
                    component = COMPONENT,
                    error = "context canceled",
                    "websocket subscription permanently failed"
                );
                return;
            }
        }
    }

    async fn subscribe_once(&self, backoff: &mut Backoff) -> Result<()> {
        self.set_subscribed(false);
        let subscribed = tokio::select! {
            () = self.cancel.cancelled() => return Ok(()),
            r = self.client.subscribe(SUB_NEW_PENDING) => r,
        };
        let (ws, id, mut sub) = match subscribed {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to subscribe to newPendingTransactions");
                return Err(e);
            }
        };
        self.set_subscribed(true);
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            topic = SUB_NEW_PENDING,
            "Subscribed to newPendingTransactions"
        );
        loop {
            let item = tokio::select! {
                () = self.cancel.cancelled() => {
                    tracing::debug!(module = "sentry", component = COMPONENT, "subscription context canceled, stopping transaction processing");
                    self.set_subscribed(false);
                    if let Some(f) = ws.pubsub_frontend() {
                        let _ = f.unsubscribe(id);
                    }
                    return Ok(());
                }
                item = sub.recv() => item,
            };
            let error = match item {
                Ok(raw) => match serde_json::from_str::<String>(raw.get()) {
                    Ok(hash) => {
                        self.add_pending(hash, None, "ws_newPendingTransactions");
                        continue;
                    }
                    Err(e) => anyhow!(e),
                },
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    anyhow!("subscription queue overflow")
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    self.client.lost_connection();
                    anyhow!("websocket connection closed")
                }
            };
            tracing::error!(module = "sentry", component = COMPONENT, error = %error, "subscription error");
            self.set_subscribed(false);
            if let Some(f) = ws.pubsub_frontend() {
                let _ = f.unsubscribe(id);
            }
            *backoff = Backoff::new(tokio::time::Instant::now().into_std());
            bail!("{SUB_NEW_PENDING} subscription ended");
        }
    }

    pub(super) async fn run_txpool_fetcher(self: Arc<Self>) {
        let every = Duration::from_secs(self.config.fetch_interval as u64);
        let mut t = tokio::time::interval_at(tokio::time::Instant::now() + every, every);
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = t.tick() => {}
            }
            if let Err(e) = self.fetch_txpool().await {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to fetch and process txpool content");
            }
        }
    }

    pub(super) async fn fetch_txpool(&self) -> Result<()> {
        let start = Instant::now();
        let raw: Box<RawValue> = self
            .txpool_breaker
            .execute(self.client.call(TXPOOL_CONTENT, ()))
            .await?;
        let response: Map<String, Value> = match serde_json::from_str::<Value>(raw.get())
            .map_err(|e| anyhow!("failed to unmarshal txpool_content response: {e}"))?
        {
            Value::Null => Map::new(),
            Value::Object(m) => m,
            other => bail!(
                "failed to unmarshal txpool_content response: expected an object, got {}",
                json_kind(&other)
            ),
        };
        let fetch_time = start.elapsed();
        let process_start = Instant::now();
        self.metrics
            .observe_rpc_duration(TXPOOL_CONTENT, fetch_time.as_secs_f64());
        if let Some(tracker) = &self.removed {
            let (removed, err) = tracker.lock().await.update(&response, SystemTime::now()).await;
            if let Some(e) = err {
                tracing::warn!(module = "sentry", component = COMPONENT, error = %e, "Failed to find transactions removed from the txpool");
            }
            if !removed.is_empty() {
                crate::execution::process_removed(&self.sentry, removed).await;
            }
        }
        let mut total = 0usize;
        let mut duplicates = 0usize;
        let mut all = std::collections::HashSet::new();
        for section in ["pending", "queued"] {
            let Some(accounts) = response.get(section).and_then(Value::as_object) else {
                continue;
            };
            for account in accounts.values() {
                let Some(txs) = account.as_object() else {
                    continue;
                };
                for tx in txs.values() {
                    total += 1;
                    let Ok(hash) = tx_hash(tx) else {
                        continue;
                    };
                    all.insert(hash.to_string());
                    if self.is_processed(hash) {
                        duplicates += 1;
                        continue;
                    }
                    self.add_pending_when_queue_has_room(
                        hash.to_string(),
                        Arc::new(tx.clone()),
                        "rpc_txpool_content",
                    )
                    .await;
                }
            }
        }
        let to_remove: Vec<String> = self
            .pending
            .lock()
            .iter()
            .filter(|(hash, r)| r.marked_for_pruning && !all.contains(*hash))
            .map(|(hash, _)| hash.clone())
            .collect();
        if !to_remove.is_empty() {
            for hash in &to_remove {
                self.mark_processed(hash);
            }
            let mut pending = self.pending.lock();
            for hash in &to_remove {
                pending.remove(hash);
            }
            drop(pending);
            self.metrics.add_outcome("pruned", to_remove.len());
        }
        let process_time = process_start.elapsed();
        let total_time = start.elapsed();
        self.metrics.observe_batch_duration(process_time.as_secs_f64());
        let pending = self.pending.lock().len();
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            pending_txs = pending,
            txpool_txs = total,
            new_with_data = 0,
            updated_with_data = 0,
            duplicate_txs = duplicates,
            removed_pruned_txs = to_remove.len(),
            fetch_time = %duration::format(fetch_time),
            process_time = %duration::format(process_time),
            total_time = %duration::format(total_time),
            "[txpool_content] Processed mempool transactions"
        );
        Ok(())
    }

    pub(super) async fn run_pending_fetcher(self: Arc<Self>) {
        let every = Duration::from_secs(self.config.fetch_interval as u64) / 3;
        let jitter = every.mul_f64(0.1 + rand::random::<f64>() * 0.8);
        if !self.sleep(jitter).await {
            return;
        }
        let mut t = tokio::time::interval_at(
            tokio::time::Instant::now() + every,
            every.max(Duration::from_nanos(1)),
        );
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = t.tick() => {}
            }
            if let Err(e) = self.fetch_pending().await {
                tracing::error!(module = "sentry", component = COMPONENT, error = %e, "Failed to fetch and process pending transactions");
            }
        }
    }

    pub(super) async fn fetch_pending(&self) -> Result<()> {
        let start = Instant::now();
        let transactions: Vec<Value> = self
            .pending_breaker
            .execute(async {
                let raw: Box<RawValue> = self.client.call(PENDING_TRANSACTIONS, ()).await?;
                match serde_json::from_str::<Value>(raw.get())? {
                    Value::Null => Ok(Vec::new()),
                    Value::Array(a) => Ok(a),
                    other => Err(anyhow!(
                        "expected an array of transactions, got {}",
                        json_kind(&other)
                    )),
                }
            })
            .await?;
        let fetch_time = start.elapsed();
        self.metrics
            .observe_rpc_duration(PENDING_TRANSACTIONS, fetch_time.as_secs_f64());
        if transactions.is_empty() {
            return Ok(());
        }
        let process_start = Instant::now();
        let (mut processed, mut duplicates) = (0usize, 0usize);
        let mut all = std::collections::HashSet::new();
        for tx in &transactions {
            let hash = match tx_hash(tx) {
                Ok(hash) => hash.to_string(),
                Err(e) => {
                    tracing::debug!(
                        module = "sentry",
                        component = COMPONENT,
                        error = %e,
                        "Failed to parse transaction data from eth_pendingTransactions"
                    );
                    continue;
                }
            };
            all.insert(hash.clone());
            if self.is_processed(&hash) {
                duplicates += 1;
                continue;
            }
            processed += 1;
            self.add_pending_when_queue_has_room(hash, Arc::new(tx.clone()), "rpc_eth_pendingTransactions")
                .await;
        }
        let to_clear: Vec<String> = self
            .pending
            .lock()
            .iter()
            .filter(|(hash, r)| r.marked_for_pruning && all.contains(*hash))
            .map(|(hash, _)| hash.clone())
            .collect();
        if !to_clear.is_empty() {
            for hash in &to_clear {
                tracing::debug!(module = "sentry", component = COMPONENT, tx_hash = %hash, "Transaction previously marked for pruning was found in eth_pendingTransactions, clearing flag");
            }
            let mut pending = self.pending.lock();
            for hash in &to_clear {
                if let Some(r) = pending.get_mut(hash) {
                    r.marked_for_pruning = false;
                }
            }
        }
        let process_time = process_start.elapsed();
        self.metrics.observe_batch_duration(process_time.as_secs_f64());
        tracing::debug!(
            module = "sentry",
            component = COMPONENT,
            total_txs = transactions.len(),
            processed_txs = processed,
            duplicate_txs = duplicates,
            new_txs = processed,
            fetch_time = %duration::format(fetch_time),
            process_time = %duration::format(process_time),
            total_time = %duration::format(start.elapsed()),
            "[eth_pendingTransactions] Processed mempool transactions"
        );
        Ok(())
    }
}

fn tx_hash(tx: &Value) -> Result<&str> {
    let Value::Object(fields) = tx else {
        bail!("expected a transaction object, got {}", json_kind(tx));
    };
    match fields.get("hash") {
        None | Some(Value::Null) => bail!("transaction has no hash"),
        Some(Value::String(hash)) if hash.parse::<B256>().is_ok() => Ok(hash),
        Some(Value::String(hash)) => bail!("invalid transaction hash {hash:?}"),
        Some(other) => bail!("expected a string transaction hash, got {}", json_kind(other)),
    }
}

fn json_kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
