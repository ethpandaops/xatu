use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};

use alloy_primitives::B256;
use alloy_rpc_types_eth::{Block, TransactionReceipt};
use anyhow::{Result, anyhow};
use parking_lot::Mutex;
use prometheus::{CounterVec, GaugeVec};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use xatu_common::metrics::{counter_vec, gauge_vec};

use super::{
    client::Client,
    head_rows::{CHUNK_BYTES, HeadRows, rows},
};
use crate::{
    events::{Converted, decorate, shift},
    sentry::Sentry,
};

const COMPONENT: &str = "execution/head";
const QUEUE: usize = 256;
const REMEMBERED: usize = 4096;
const MAX_WALK: usize = 256;
const BLOCK_ATTEMPTS: usize = 10;
const RECEIPT_ATTEMPTS: usize = 3;
const RETRY: Duration = Duration::from_millis(500);

struct Vecs {
    blocks: CounterVec,
    failures: CounterVec,
    events: CounterVec,
    latest: GaugeVec,
}

fn vecs() -> &'static Vecs {
    static VECS: OnceLock<Vecs> = OnceLock::new();
    VECS.get_or_init(|| Vecs {
        blocks: counter_vec(
            "execution_head_blocks_total",
            "Execution blocks collected at chain head, by whether the node served their receipts",
            &["network_id", "receipts"],
        ),
        failures: counter_vec(
            "execution_head_failures_total",
            "Execution blocks at chain head that were not collected, by reason",
            &["network_id", "reason"],
        ),
        events: counter_vec(
            "execution_head_events_total",
            "Execution head events handed to the outputs, by event",
            &["network_id", "event"],
        ),
        latest: gauge_vec(
            "execution_head_block_number",
            "Number of the latest execution block collected at chain head",
            &["network_id"],
        ),
    })
}

/// Hashes already sent, oldest first out.
#[derive(Default)]
struct Sent {
    set: HashSet<B256>,
    order: VecDeque<B256>,
}

impl Sent {
    fn contains(&self, hash: &B256) -> bool {
        self.set.contains(hash)
    }

    fn insert(&mut self, hash: B256) {
        if self.set.insert(hash) {
            self.order.push_back(hash);
        }
        while self.order.len() > REMEMBERED {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
    }
}

/// Collects execution blocks by hash as the beacon node sees their payloads, and sends their
/// header, transactions, receipts and logs as `EXECUTION_HEAD_*` events. Its failures never mark
/// the execution watchers unhealthy, so a node that cannot serve receipts does not restart them.
pub(crate) struct HeadCollector {
    queue: mpsc::Sender<B256>,
    network: String,
}

impl HeadCollector {
    pub(crate) fn start(sentry: &Arc<Sentry>, network: &str, cancel: CancellationToken) -> Arc<Self> {
        let (queue, rx) = mpsc::channel(QUEUE);
        let worker = Worker {
            sentry: sentry.clone(),
            network: network.to_string(),
            sent: Mutex::new(Sent::default()),
        };
        tokio::spawn(xatu_common::logging::in_task_context(async move {
            worker.run(rx, cancel).await;
        }));
        tracing::info!(
            module = "sentry",
            component = COMPONENT,
            "Execution head collector started"
        );
        Arc::new(Self {
            queue,
            network: network.to_string(),
        })
    }

    /// Queues an execution block hash seen in a beacon block or an execution payload event.
    pub(crate) fn on_execution_block(&self, hash: B256) {
        if self.queue.try_send(hash).is_err() {
            vecs()
                .failures
                .with_label_values(&[self.network.as_str(), "queue_full"])
                .inc();
        }
    }
}

struct Worker {
    sentry: Arc<Sentry>,
    network: String,
    sent: Mutex<Sent>,
}

impl Worker {
    async fn run(&self, mut rx: mpsc::Receiver<B256>, cancel: CancellationToken) {
        loop {
            let hash = tokio::select! {
                () = cancel.cancelled() => return,
                h = rx.recv() => match h {
                    Some(h) => h,
                    None => return,
                },
            };
            let collected = tokio::select! {
                () = cancel.cancelled() => return,
                r = self.collect(hash) => r,
            };
            if let Err(e) = collected {
                tracing::warn!(
                    module = "sentry",
                    component = COMPONENT,
                    error = %e,
                    block_hash = %format!("{hash:#x}"),
                    "Failed to collect execution block at head"
                );
            }
        }
    }

    fn fail(&self, reason: &str) {
        vecs()
            .failures
            .with_label_values(&[self.network.as_str(), reason])
            .inc();
    }

    async fn collect(&self, hash: B256) -> Result<()> {
        if self.sent.lock().contains(&hash) {
            return Ok(());
        }
        let client = self
            .sentry
            .execution
            .client(&self.sentry)
            .await
            .inspect_err(|_| self.fail("client"))?;
        let chain = walk(
            hash,
            &mut Node {
                worker: self,
                client: &client,
            },
        )
        .await?;
        for block in chain.into_iter().rev() {
            self.send(&client, block).await?;
        }
        Ok(())
    }

    /// Rows for the block. Receipts that do not rebuild the receipts root are dropped and the
    /// block is sent with its header and transactions. A block whose header or transactions do
    /// not check out is marked sent, so it never holds back the blocks after it.
    fn checked_rows(&self, block: &Block, receipts: Option<&[TransactionReceipt]>) -> Option<HeadRows> {
        let hash = block.header.hash;
        let error = match rows(block, receipts) {
            Ok(r) => return Some(r),
            Err(e) => e,
        };
        if receipts.is_some()
            && let Ok(r) = rows(block, None)
        {
            self.fail("receipts_mismatch");
            tracing::warn!(module = "sentry", component = COMPONENT, error = %error, block_hash = %format!("{hash:#x}"), "Sending execution block without its receipts");
            return Some(r);
        }
        self.fail("mismatch");
        tracing::warn!(module = "sentry", component = COMPONENT, error = %error, block_hash = %format!("{hash:#x}"), "Skipping execution block that does not match its header");
        self.sent.lock().insert(hash);
        None
    }

    async fn send(&self, client: &Client, block: Block) -> Result<()> {
        let hash = block.header.hash;
        let number = block.header.inner.number;
        let receipts = fetch_receipts(client, hash).await;
        let Some(rows) = self.checked_rows(&block, receipts.as_deref()) else {
            return Ok(());
        };
        let served = if rows.block.log_count.is_some() {
            "served"
        } else {
            "missing"
        };
        let drift = self.sentry.drift_ms();
        let now = shift(SystemTime::now(), drift);
        for (name, data) in rows.events(CHUNK_BYTES) {
            let event = name.as_str_name();
            let c = Converted {
                name,
                data,
                extra: None,
            };
            self.sentry
                .handle(decorate(c, now, self.sentry.client_meta(drift)))
                .await
                .inspect_err(|_| self.fail("not_synced"))?;
            vecs()
                .events
                .with_label_values(&[self.network.as_str(), event])
                .inc();
        }
        self.sent.lock().insert(hash);
        vecs()
            .blocks
            .with_label_values(&[self.network.as_str(), served])
            .inc();
        vecs()
            .latest
            .with_label_values(&[self.network.as_str()])
            .set(number as f64);
        self.sentry.add_event_stream_events("execution_head", 1);
        Ok(())
    }
}

trait Ancestry {
    fn sent(&self, hash: &B256) -> bool;
    async fn block(&mut self, hash: B256, attempts: usize) -> Result<Block>;
    async fn finalized(&mut self) -> Result<u64>;
}

struct Node<'a> {
    worker: &'a Worker,
    client: &'a Client,
}

impl Ancestry for Node<'_> {
    fn sent(&self, hash: &B256) -> bool {
        self.worker.sent.lock().contains(hash)
    }

    async fn block(&mut self, hash: B256, attempts: usize) -> Result<Block> {
        fetch_block(self.client, hash, attempts)
            .await
            .inspect_err(|_| self.worker.fail("block"))
    }

    async fn finalized(&mut self) -> Result<u64> {
        fetch_finalized(self.client)
            .await
            .inspect_err(|_| self.worker.fail("finalized"))
    }
}

/// The blocks to send for a new block hash, newest first: the block, then its ancestors back to
/// one whose parent was already sent, to the node's finalized block, or to `MAX_WALK` blocks. A
/// node without a finalized block leaves `MAX_WALK` as the only bound, and an ancestor the node
/// cannot serve ends the walk.
/// Sent blocks are keyed by hash, so after a reorg the new branch is sent at heights the old one
/// already filled.
async fn walk(start: B256, node: &mut impl Ancestry) -> Result<Vec<Block>> {
    let mut chain = Vec::new();
    let mut next = start;
    let mut limit = None;
    loop {
        let block = if chain.is_empty() {
            node.block(next, BLOCK_ATTEMPTS).await?
        } else {
            match node.block(next, 1).await {
                Ok(b) => b,
                Err(_) => return Ok(chain),
            }
        };
        let (number, parent) = (block.header.inner.number, block.header.inner.parent_hash);
        chain.push(block);
        if chain.len() >= MAX_WALK || node.sent(&parent) {
            return Ok(chain);
        }
        let limit = match limit {
            Some(l) => l,
            None => *limit.insert(node.finalized().await.unwrap_or(0)),
        };
        if number <= limit.saturating_add(1) {
            return Ok(chain);
        }
        next = parent;
    }
}

async fn fetch_block(client: &Client, hash: B256, attempts: usize) -> Result<Block> {
    for attempt in 1..=attempts {
        if let Some(block) = client
            .call_quietly::<_, Option<Block>>("eth_getBlockByHash", (hash, true))
            .await?
        {
            return Ok(block);
        }
        if attempt < attempts {
            tokio::time::sleep(RETRY).await;
        }
    }
    Err(anyhow!("node does not have block {hash:#x}"))
}

/// `None` when the node serves no receipts for the block, which happens for a block it imported
/// but never made its head.
async fn fetch_receipts(client: &Client, hash: B256) -> Option<Vec<TransactionReceipt>> {
    for attempt in 1..=RECEIPT_ATTEMPTS {
        match client
            .call_quietly::<_, Option<Vec<TransactionReceipt>>>("eth_getBlockReceipts", (hash,))
            .await
        {
            Ok(Some(receipts)) => return Some(receipts),
            Ok(None) if attempt < RECEIPT_ATTEMPTS => tokio::time::sleep(RETRY).await,
            Ok(None) | Err(_) => return None,
        }
    }
    None
}

async fn fetch_finalized(client: &Client) -> Result<u64> {
    let block: Option<Block<B256>> = client
        .call_quietly("eth_getBlockByNumber", ("finalized", false))
        .await?;
    block
        .map(|b| b.header.inner.number)
        .ok_or_else(|| anyhow!("node has no finalized block"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use alloy_rpc_types_eth::Header;

    use super::*;

    fn block(hash: u8, number: u64, parent: u8) -> Block {
        Block {
            header: Header {
                hash: B256::repeat_byte(hash),
                inner: alloy_consensus::Header {
                    number,
                    parent_hash: B256::repeat_byte(parent),
                    ..Default::default()
                },
                total_difficulty: None,
                size: None,
            },
            ..Default::default()
        }
    }

    struct Fake {
        blocks: HashMap<B256, Block>,
        sent: HashSet<B256>,
        finalized: Option<u64>,
    }

    impl Ancestry for Fake {
        fn sent(&self, hash: &B256) -> bool {
            self.sent.contains(hash)
        }

        fn block(&mut self, hash: B256, _: usize) -> impl Future<Output = Result<Block>> {
            std::future::ready(self.blocks.get(&hash).cloned().ok_or_else(|| anyhow!("missing")))
        }

        fn finalized(&mut self) -> impl Future<Output = Result<u64>> {
            std::future::ready(self.finalized.ok_or_else(|| anyhow!("no finalized block")))
        }
    }

    async fn chain(blocks: &[Block], start: u8, sent: &[u8], finalized: u64) -> Vec<u8> {
        let mut fake = Fake {
            blocks: blocks.iter().map(|b| (b.header.hash, b.clone())).collect(),
            sent: sent.iter().map(|b| B256::repeat_byte(*b)).collect(),
            finalized: Some(finalized),
        };
        walk(B256::repeat_byte(start), &mut fake)
            .await
            .unwrap()
            .iter()
            .map(|b| b.header.hash.0[0])
            .collect()
    }

    #[tokio::test]
    async fn a_block_whose_parent_was_sent_is_sent_alone() {
        let blocks = [block(1, 100, 9), block(2, 101, 1)];
        assert_eq!(chain(&blocks, 2, &[1], 50).await, vec![2]);
    }

    #[tokio::test]
    async fn after_a_restart_the_walk_stops_above_the_finalized_block() {
        let blocks = [
            block(1, 100, 9),
            block(2, 101, 1),
            block(3, 102, 2),
            block(4, 103, 3),
        ];
        assert_eq!(chain(&blocks, 4, &[], 100).await, vec![4, 3, 2]);
    }

    #[tokio::test]
    async fn a_reorg_sends_the_new_branch_at_heights_the_old_one_filled() {
        let blocks = [
            block(1, 100, 9),
            block(2, 101, 1),
            block(5, 101, 1),
            block(6, 102, 5),
        ];
        assert_eq!(chain(&blocks, 6, &[1, 2], 50).await, vec![6, 5]);
    }

    #[tokio::test]
    async fn a_node_without_a_finalized_block_still_gets_its_head_sent() {
        let blocks = [block(1, 100, 9), block(2, 101, 1), block(3, 102, 2)];
        let mut fake = Fake {
            blocks: blocks.iter().map(|b| (b.header.hash, b.clone())).collect(),
            sent: HashSet::new(),
            finalized: None,
        };
        let got: Vec<u8> = walk(B256::repeat_byte(3), &mut fake)
            .await
            .unwrap()
            .iter()
            .map(|b| b.header.hash.0[0])
            .collect();
        assert_eq!(got, vec![3, 2, 1]);
    }

    #[tokio::test]
    async fn the_walk_stops_after_its_limit_while_the_chain_is_not_finalizing() {
        let blocks: Vec<Block> = (0..=255u8)
            .map(|i| block(i, 1_000 + u64::from(i), i.wrapping_sub(1)))
            .collect();
        assert_eq!(chain(&blocks, 255, &[], 0).await.len(), MAX_WALK);
    }
}
