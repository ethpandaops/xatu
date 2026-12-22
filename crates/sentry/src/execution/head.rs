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
use tokio::{sync::mpsc, time::Instant};
use tokio_util::sync::CancellationToken;
use xatu_common::{
    filter::EventFilter,
    metrics::{counter_vec, gauge_vec},
    output,
    processor::ShippingMethod,
};
use xatu_proto::xatu::{ClientMeta, DecoratedEvent, Event, Meta, ModuleName, event::Name};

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
const UNDELIVERED: usize = 1024;
const DELIVERY_ATTEMPTS: u32 = 12;
/// The wait before the first redelivery of a block an output did not accept. It doubles with
/// each attempt up to [`MAX_REDELIVER_AFTER`], so the attempts span about 40 minutes.
pub(super) const REDELIVER_AFTER: Duration = Duration::from_secs(12);
const MAX_REDELIVER_AFTER: Duration = Duration::from_secs(300);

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

struct Undelivered {
    hash: B256,
    attempts: u32,
    due: Instant,
}

enum Queued {
    Again,
    DroppingOldest(B256),
    Exhausted,
}

#[derive(Default)]
struct Redeliveries {
    queue: VecDeque<Undelivered>,
}

impl Redeliveries {
    fn contains(&self, hash: &B256) -> bool {
        self.queue.iter().any(|u| u.hash == *hash)
    }

    fn next_due(&self) -> Option<Instant> {
        self.queue.iter().map(|u| u.due).min()
    }

    fn take_due(&mut self, now: Instant) -> Option<Undelivered> {
        let i = self.queue.iter().position(|u| u.due <= now)?;
        self.queue.remove(i)
    }

    fn push(&mut self, hash: B256, attempts: u32, first_wait: Duration) -> Queued {
        if attempts >= DELIVERY_ATTEMPTS {
            return Queued::Exhausted;
        }
        let wait = first_wait
            .saturating_mul(1u32.checked_shl(attempts - 1).unwrap_or(u32::MAX))
            .min(MAX_REDELIVER_AFTER.max(first_wait));
        let dropped = if self.queue.len() >= UNDELIVERED {
            self.queue.pop_front()
        } else {
            None
        };
        self.queue.push_back(Undelivered {
            hash,
            attempts,
            due: Instant::now() + wait,
        });
        dropped.map_or(Queued::Again, |u| Queued::DroppingOldest(u.hash))
    }
}

/// Names the outputs that take head events but ship them async. Such an output reports an event
/// accepted once it is queued, so a block it then fails to export is not sent again.
pub(crate) fn async_head_outputs(outputs: &[output::Config]) -> Vec<String> {
    let head = |name: Name| DecoratedEvent {
        event: Some(Event {
            name: name as i32,
            ..Event::default()
        }),
        meta: Some(Meta {
            client: Some(ClientMeta {
                module_name: ModuleName::Sentry as i32,
                ..ClientMeta::default()
            }),
            ..Meta::default()
        }),
        ..DecoratedEvent::default()
    };
    let events = [
        Name::ExecutionHeadBlock,
        Name::ExecutionHeadTransaction,
        Name::ExecutionHeadReceipts,
        Name::ExecutionHeadLogs,
    ]
    .map(head);
    outputs
        .iter()
        .filter(|o| o.shipping_method != Some(ShippingMethod::Sync))
        .filter(|o| {
            EventFilter::new(&o.filter).is_ok_and(|f| {
                events
                    .iter()
                    .any(|e| f.should_be_dropped(e).is_ok_and(|dropped| !dropped))
            })
        })
        .map(|o| o.name.clone())
        .collect()
}

/// Collects execution blocks by hash as the beacon node sees their payloads, and sends their
/// header, transactions, receipts and logs as `EXECUTION_HEAD_*` events. Its failures never mark
/// the execution watchers unhealthy, so a node that cannot serve receipts does not restart them.
pub(crate) struct HeadCollector {
    queue: mpsc::Sender<B256>,
    network: String,
}

impl HeadCollector {
    /// Starts the collector. A block that an output did not accept is sent again after
    /// `redeliver_after`, doubling with each attempt, while newer blocks go ahead of it.
    pub(crate) fn start(
        sentry: &Arc<Sentry>,
        network: &str,
        redeliver_after: Duration,
        cancel: CancellationToken,
    ) -> Arc<Self> {
        let (queue, rx) = mpsc::channel(QUEUE);
        let worker = Worker {
            sentry: sentry.clone(),
            network: network.to_string(),
            sent: Mutex::new(Sent::default()),
            redeliveries: Mutex::new(Redeliveries::default()),
            redeliver_after,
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
    redeliveries: Mutex<Redeliveries>,
    redeliver_after: Duration,
}

enum Next {
    Head(B256),
    Redeliver,
}

impl Worker {
    async fn run(&self, mut rx: mpsc::Receiver<B256>, cancel: CancellationToken) {
        loop {
            let due = self.redeliveries.lock().next_due();
            let next = tokio::select! {
                biased;
                () = cancel.cancelled() => return,
                h = rx.recv() => match h {
                    Some(h) => Next::Head(h),
                    None => return,
                },
                () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => Next::Redeliver,
            };
            let hash = match next {
                Next::Head(hash) => hash,
                Next::Redeliver => {
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        () = self.redeliver() => {}
                    }
                    continue;
                }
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

    async fn redeliver(&self) {
        let Some(u) = self.redeliveries.lock().take_due(Instant::now()) else {
            return;
        };
        if self.sent.lock().contains(&u.hash) {
            return;
        }
        let attempts = u.attempts + 1;
        let block = match self.sentry.execution.client(&self.sentry).await {
            Ok(client) => fetch_block(&client, u.hash, true, 1).await.map(|b| (client, b)),
            Err(e) => Err(e),
        };
        let Ok((client, block)) = block else {
            self.fail("redelivery_fetch");
            self.retry_later(u.hash, attempts);
            return;
        };
        if !self.send(&client, block).await.unwrap_or(false) {
            self.undelivered(u.hash, attempts);
        }
    }

    fn undelivered(&self, hash: B256, attempts: u32) {
        self.fail("undelivered");
        self.retry_later(hash, attempts);
    }

    /// A block given up on counts as sent, so a later walk stops at it instead of queueing it
    /// again with fresh attempts.
    fn retry_later(&self, hash: B256, attempts: u32) {
        let queued = self
            .redeliveries
            .lock()
            .push(hash, attempts, self.redeliver_after);
        match queued {
            Queued::Again => {}
            Queued::DroppingOldest(dropped) => {
                self.fail("redelivery_dropped");
                self.sent.lock().insert(dropped);
            }
            Queued::Exhausted => {
                self.fail("redelivery_exhausted");
                self.sent.lock().insert(hash);
                tracing::warn!(module = "sentry", component = COMPONENT, attempts, block_hash = %format!("{hash:#x}"), "Giving up on sending an execution block again");
            }
        }
    }

    async fn collect(&self, hash: B256) -> Result<()> {
        if self.sent.lock().contains(&hash) || self.redeliveries.lock().contains(&hash) {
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
        for hash in chain.into_iter().rev() {
            if self.redeliveries.lock().contains(&hash) {
                continue;
            }
            let Ok(block) = fetch_block(&client, hash, true, 1).await else {
                self.fail("block");
                tracing::warn!(module = "sentry", component = COMPONENT, block_hash = %format!("{hash:#x}"), "Skipping execution block the node no longer serves in full");
                continue;
            };
            if !self.send(&client, block).await? {
                self.undelivered(hash, 1);
            }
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

    /// Every event is sent even after one is refused, so an output that always refuses one kind
    /// of event does not cost the others. The block only counts as sent when all were accepted.
    async fn send(&self, client: &Client, block: Block) -> Result<bool> {
        let hash = block.header.hash;
        let number = block.header.inner.number;
        let receipts = fetch_receipts(client, hash).await;
        let Some(rows) = self.checked_rows(&block, receipts.as_deref()) else {
            return Ok(true);
        };
        let served = if rows.block.log_count.is_some() {
            "served"
        } else {
            "missing"
        };
        let drift = self.sentry.drift_ms();
        let now = shift(SystemTime::now(), drift);
        let mut all_accepted = true;
        for (name, data) in rows.events(CHUNK_BYTES) {
            let event = name.as_str_name();
            let c = Converted {
                name,
                data,
                extra: None,
            };
            let accepted = self
                .sentry
                .deliver(decorate(c, now, self.sentry.client_meta(drift)))
                .await
                .inspect_err(|_| self.fail("not_synced"))?;
            if !accepted {
                all_accepted = false;
                continue;
            }
            vecs()
                .events
                .with_label_values(&[self.network.as_str(), event])
                .inc();
        }
        if !all_accepted {
            return Ok(false);
        }
        self.sent.lock().insert(hash);
        vecs()
            .blocks
            .with_label_values(&[self.network.as_str(), served])
            .inc();
        let latest = vecs().latest.with_label_values(&[self.network.as_str()]);
        if number as f64 > latest.get() {
            latest.set(number as f64);
        }
        self.sentry.add_event_stream_events("execution_head", 1);
        Ok(true)
    }
}

trait Ancestry {
    fn sent(&self, hash: &B256) -> bool;
    async fn link(&mut self, hash: B256, attempts: usize) -> Result<Link>;
    async fn finalized(&mut self) -> Result<u64>;
}

struct Link {
    number: u64,
    parent: B256,
}

struct Node<'a> {
    worker: &'a Worker,
    client: &'a Client,
}

impl Ancestry for Node<'_> {
    fn sent(&self, hash: &B256) -> bool {
        self.worker.sent.lock().contains(hash) || self.worker.redeliveries.lock().contains(hash)
    }

    async fn link(&mut self, hash: B256, attempts: usize) -> Result<Link> {
        fetch_block::<B256>(self.client, hash, false, attempts)
            .await
            .map(|b| Link {
                number: b.header.inner.number,
                parent: b.header.inner.parent_hash,
            })
            .inspect_err(|_| self.worker.fail("block"))
    }

    async fn finalized(&mut self) -> Result<u64> {
        fetch_finalized(self.client)
            .await
            .inspect_err(|_| self.worker.fail("finalized"))
    }
}

/// The hashes of the blocks to send for a new block hash, newest first: the block, then its
/// ancestors back to one whose parent was already sent, to the node's finalized block, or to
/// `MAX_WALK` blocks. A node without a finalized block leaves `MAX_WALK` as the only bound, and an
/// ancestor the node cannot serve ends the walk.
/// Sent blocks are keyed by hash, so after a reorg the new branch is sent at heights the old one
/// already filled.
async fn walk(start: B256, node: &mut impl Ancestry) -> Result<Vec<B256>> {
    let mut chain = Vec::new();
    let mut next = start;
    let mut limit = None;
    loop {
        let link = if chain.is_empty() {
            node.link(next, BLOCK_ATTEMPTS).await?
        } else {
            match node.link(next, 1).await {
                Ok(l) => l,
                Err(_) => return Ok(chain),
            }
        };
        chain.push(next);
        if chain.len() >= MAX_WALK || node.sent(&link.parent) {
            return Ok(chain);
        }
        let limit = match limit {
            Some(l) => l,
            None => *limit.insert(node.finalized().await.unwrap_or(0)),
        };
        if link.number <= limit.saturating_add(1) {
            return Ok(chain);
        }
        next = link.parent;
    }
}

async fn fetch_block<T>(client: &Client, hash: B256, full: bool, attempts: usize) -> Result<Block<T>>
where
    Option<Block<T>>: alloy_json_rpc::RpcRecv,
{
    for attempt in 1..=attempts {
        if let Some(block) = client
            .call_quietly::<_, Option<Block<T>>>("eth_getBlockByHash", (hash, full))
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

/// `None` when the node serves no receipts for the block after `RECEIPT_ATTEMPTS` tries, which
/// happens for a block it imported but never made its head.
async fn fetch_receipts(client: &Client, hash: B256) -> Option<Vec<TransactionReceipt>> {
    for attempt in 1..=RECEIPT_ATTEMPTS {
        if let Ok(Some(receipts)) = client
            .call_quietly::<_, Option<Vec<TransactionReceipt>>>("eth_getBlockReceipts", (hash,))
            .await
        {
            return Some(receipts);
        }
        if attempt < RECEIPT_ATTEMPTS {
            tokio::time::sleep(RETRY).await;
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
    use std::{collections::HashMap, io::Read as _};

    use serde_json::{Value, json};
    use xatu_proto::xatu::event::Name;

    use super::*;
    use crate::config::{Config, EthereumConfig, ExecutionConfig};

    fn link(hash: u8, number: u64, parent: u8) -> (B256, (u64, B256)) {
        (B256::repeat_byte(hash), (number, B256::repeat_byte(parent)))
    }

    struct Fake {
        links: HashMap<B256, (u64, B256)>,
        sent: HashSet<B256>,
        finalized: Option<u64>,
    }

    impl Ancestry for Fake {
        fn sent(&self, hash: &B256) -> bool {
            self.sent.contains(hash)
        }

        fn link(&mut self, hash: B256, _: usize) -> impl Future<Output = Result<Link>> {
            std::future::ready(
                self.links
                    .get(&hash)
                    .map(|&(number, parent)| Link { number, parent })
                    .ok_or_else(|| anyhow!("missing")),
            )
        }

        fn finalized(&mut self) -> impl Future<Output = Result<u64>> {
            std::future::ready(self.finalized.ok_or_else(|| anyhow!("no finalized block")))
        }
    }

    async fn walked(
        links: &[(B256, (u64, B256))],
        start: u8,
        sent: &[u8],
        finalized: Option<u64>,
    ) -> Vec<u8> {
        let mut fake = Fake {
            links: links.iter().copied().collect(),
            sent: sent.iter().map(|b| B256::repeat_byte(*b)).collect(),
            finalized,
        };
        walk(B256::repeat_byte(start), &mut fake)
            .await
            .unwrap()
            .iter()
            .map(|h| h.0[0])
            .collect()
    }

    #[tokio::test]
    async fn a_block_whose_parent_was_sent_is_sent_alone() {
        let links = [link(1, 100, 9), link(2, 101, 1)];
        assert_eq!(walked(&links, 2, &[1], Some(50)).await, vec![2]);
    }

    #[tokio::test]
    async fn after_a_restart_the_walk_stops_above_the_finalized_block() {
        let links = [link(1, 100, 9), link(2, 101, 1), link(3, 102, 2), link(4, 103, 3)];
        assert_eq!(walked(&links, 4, &[], Some(100)).await, vec![4, 3, 2]);
    }

    #[tokio::test]
    async fn a_reorg_sends_the_new_branch_at_heights_the_old_one_filled() {
        let links = [link(1, 100, 9), link(2, 101, 1), link(5, 101, 1), link(6, 102, 5)];
        assert_eq!(walked(&links, 6, &[1, 2], Some(50)).await, vec![6, 5]);
    }

    #[tokio::test]
    async fn a_node_without_a_finalized_block_still_gets_its_head_sent() {
        let links = [link(1, 100, 9), link(2, 101, 1), link(3, 102, 2)];
        assert_eq!(walked(&links, 3, &[], None).await, vec![3, 2, 1]);
    }

    #[tokio::test]
    async fn the_walk_stops_after_its_limit_while_the_chain_is_not_finalizing() {
        let links: Vec<_> = (0..=255u8)
            .map(|i| link(i, 1_000 + u64::from(i), i.wrapping_sub(1)))
            .collect();
        assert_eq!(walked(&links, 255, &[], Some(0)).await.len(), MAX_WALK);
    }

    fn recorded_block() -> Value {
        let mut raw = String::new();
        flate2::read::GzDecoder::new(&include_bytes!("testdata/head_block_26631768.json.gz")[..])
            .read_to_string(&mut raw)
            .unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    async fn node(recorded: Value) -> String {
        let rpc = move |axum::Json(req): axum::Json<Value>| {
            let recorded = recorded.clone();
            async move {
                let block = &recorded["block"];
                let mut header = block.clone();
                header["transactions"] = block["transactions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| t["hash"].clone())
                    .collect();
                let result = match req["method"].as_str().unwrap() {
                    "web3_clientVersion" => json!("Geth/test"),
                    "eth_chainId" => json!("0x1"),
                    "eth_getBlockByHash" if req["params"][1] == json!(true) => block.clone(),
                    "eth_getBlockByHash" => header,
                    "eth_getBlockReceipts" => recorded["receipts"].clone(),
                    "eth_getBlockByNumber" => {
                        let number = u64::from_str_radix(
                            block["number"].as_str().unwrap().trim_start_matches("0x"),
                            16,
                        )
                        .unwrap();
                        header["number"] = json!(format!("{:#x}", number - 1));
                        header
                    }
                    other => panic!("unexpected method {other}"),
                };
                axum::Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": result}))
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = axum::Router::new().route("/", axum::routing::post(rpc));
        tokio::spawn(async move { axum::serve(listener, router).await });
        format!("http://{addr}")
    }

    /// An output that refuses the first `refusals` head events and reports the ones it accepts.
    struct Flaky {
        refusals: Mutex<usize>,
        accepted: mpsc::UnboundedSender<Name>,
    }

    #[async_trait::async_trait]
    impl output::Sink for Flaky {
        async fn start(&self) -> Result<()> {
            Ok(())
        }
        async fn stop(&self) -> Result<()> {
            Ok(())
        }
        fn sink_type(&self) -> &'static str {
            "flaky"
        }
        fn name(&self) -> &'static str {
            "flaky"
        }
        async fn handle_new_decorated_events(&self, events: Vec<output::Event>) -> Result<()> {
            for event in events {
                let name = Name::try_from(event.event.as_ref().unwrap().name).unwrap();
                if !name.as_str_name().starts_with("EXECUTION_HEAD_") {
                    continue;
                }
                {
                    let mut refusals = self.refusals.lock();
                    if *refusals > 0 {
                        *refusals -= 1;
                        return Err(anyhow!("export timed out after 30s"));
                    }
                }
                let _ = self.accepted.send(name);
            }
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_block_an_output_refused_is_sent_again_in_full() {
        let recorded = recorded_block();
        let hash: B256 = recorded["block"]["hash"].as_str().unwrap().parse().unwrap();
        let genesis_time = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 1000;
        let ethereum = EthereumConfig {
            beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
            ..Default::default()
        };
        let (beacon, _) = crate::beacon::BeaconNode::new(&ethereum, false, false).unwrap();
        beacon.bootstrap().await;
        beacon.spawn_pollers();
        beacon.start_services().await.unwrap();
        let (accepted, mut rx) = mpsc::unbounded_channel();
        let sentry = Sentry::new(
            Config {
                ethereum,
                execution: ExecutionConfig {
                    enabled: true,
                    rpc_address: node(recorded).await,
                    ..Default::default()
                },
                ..Default::default()
            },
            String::new(),
            beacon,
            vec![Arc::new(Flaky {
                refusals: Mutex::new(2),
                accepted,
            })],
        );
        let collector = HeadCollector::start(
            &sentry,
            "mainnet",
            Duration::from_millis(50),
            CancellationToken::new(),
        );
        collector.on_execution_block(hash);
        let mut kinds = HashSet::new();
        tokio::time::timeout(Duration::from_secs(20), async {
            while kinds.len() < 4 {
                kinds.insert(rx.recv().await.unwrap());
            }
        })
        .await
        .unwrap_or_else(|_| panic!("only {kinds:?} were accepted"));
    }

    #[test]
    fn async_outputs_that_take_head_events_are_named() {
        let output = |name: &str, shipping: Option<ShippingMethod>, filter: &str| output::Config {
            name: name.to_string(),
            sink_type: "xatu".to_string(),
            config: None,
            filter: serde_yaml::from_str(filter).unwrap(),
            shipping_method: shipping,
        };
        let outputs = [
            output("default-async", None, "{}"),
            output(
                "head-sync",
                Some(ShippingMethod::Sync),
                "eventNames: [EXECUTION_HEAD_BLOCK]",
            ),
            output(
                "head-async",
                Some(ShippingMethod::Async),
                "eventNames: [EXECUTION_HEAD_BLOCK]",
            ),
            output(
                "partly-excluded",
                None,
                "excludeEventNames: [EXECUTION_HEAD_BLOCK]",
            ),
            output(
                "general",
                None,
                "excludeEventNames: [EXECUTION_HEAD_BLOCK, EXECUTION_HEAD_TRANSACTION, EXECUTION_HEAD_RECEIPTS, EXECUTION_HEAD_LOGS]",
            ),
            output("beacon-only", None, "eventNames: [BEACON_API_ETH_V1_EVENTS_HEAD]"),
        ];
        assert_eq!(
            async_head_outputs(&outputs),
            vec!["default-async", "head-async", "partly-excluded"]
        );
    }
}
