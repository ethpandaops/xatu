mod ws;

use alloy_primitives::B256;
use serde_json::{Map, json};

use self::ws::ws_node;
use super::{
    processor::GET_TRANSACTION_BY_HASH,
    sources::{PENDING_TRANSACTIONS, TXPOOL_CONTENT},
    *,
};

fn hash(n: u8) -> String {
    format!("0x{}", hex::encode(B256::with_last_byte(n)))
}

fn malformed() -> Vec<Value> {
    vec![
        json!(null),
        json!(7),
        json!({}),
        json!({"hash": null}),
        json!({"hash": ""}),
        json!({"hash": "0x01"}),
        json!({"hash": 5}),
    ]
}

fn valid(n: u8) -> Value {
    json!({"hash": hash(n), "nonce": format!("0x{n}")})
}

fn pending_transactions() -> Value {
    let mut txs = malformed();
    txs.extend([valid(1), valid(2)]);
    Value::Array(txs)
}

fn txpool_content() -> Value {
    let account = |txs: Vec<Value>| -> Value {
        Value::Object(
            txs.into_iter()
                .enumerate()
                .map(|(nonce, tx)| (nonce.to_string(), tx))
                .collect(),
        )
    };
    let mut pending = malformed();
    let mut queued = pending.split_off(4);
    pending.push(valid(3));
    queued.push(valid(4));
    json!({
        "pending": {"0xaa": account(pending)},
        "queued": {"0xbb": account(queued)},
    })
}

async fn rpc(axum::Json(req): axum::Json<Value>) -> axum::Json<Value> {
    let result = match req["method"].as_str() {
        Some(PENDING_TRANSACTIONS) => pending_transactions(),
        Some(TXPOOL_CONTENT) => txpool_content(),
        other => panic!("unexpected method {other:?}"),
    };
    axum::Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": result}))
}

async fn watcher(network: &str) -> Arc<MempoolWatcher> {
    watcher_with(network, ExecutionConfig::default()).await
}

async fn watcher_with(network: &str, config: ExecutionConfig) -> Arc<MempoolWatcher> {
    let ethereum = crate::config::EthereumConfig {
        beacon_node_address: "http://127.0.0.1:1".to_string(),
        ..Default::default()
    };
    let (beacon, _) = crate::beacon::BeaconNode::new(&ethereum, false, false).unwrap();
    let sentry = Sentry::new(
        crate::config::Config::default(),
        String::new(),
        beacon,
        Vec::new(),
    );
    let rpc = axum::Router::new().route("/", axum::routing::post(rpc));
    watcher_on(network, config, rpc, sentry).await
}

async fn watcher_on(
    network: &str,
    config: ExecutionConfig,
    rpc: axum::Router,
    sentry: Arc<Sentry>,
) -> Arc<MempoolWatcher> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, rpc).await });
    let config = Arc::new(ExecutionConfig {
        rpc_address: format!("http://{addr}"),
        ..config
    });
    let cancel = CancellationToken::new();
    let client = Client::new(config.clone(), cancel.clone()).await.unwrap();
    MempoolWatcher::new(sentry, client, config, Metrics::new(network), false, cancel)
}

struct Emitted(mpsc::UnboundedSender<String>);

#[async_trait::async_trait]
impl xatu_common::output::Sink for Emitted {
    async fn start(&self) -> Result<()> {
        Ok(())
    }
    async fn stop(&self) -> Result<()> {
        Ok(())
    }
    fn sink_type(&self) -> &'static str {
        "emitted"
    }
    fn name(&self) -> &'static str {
        "emitted"
    }
    async fn handle_new_decorated_events(&self, events: Vec<xatu_common::output::Event>) -> Result<()> {
        for event in events {
            if let Some(xatu_proto::xatu::decorated_event::Data::MempoolTransactionV2(raw)) = &event.data {
                let _ = self.0.send(raw.clone());
            }
        }
        Ok(())
    }
}

async fn emitting_watcher(
    network: &str,
    config: ExecutionConfig,
    rpc: axum::Router,
) -> (Arc<MempoolWatcher>, mpsc::UnboundedReceiver<String>) {
    let genesis_time = SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 1000;
    let ethereum = crate::config::EthereumConfig {
        beacon_node_address: crate::beacon::tests::mock_beacon(genesis_time).await,
        ..Default::default()
    };
    let (beacon, _) = crate::beacon::BeaconNode::new(&ethereum, false, false).unwrap();
    beacon.bootstrap().await;
    beacon.spawn_pollers();
    beacon.start_services().await.unwrap();
    let (emitted, rx) = mpsc::unbounded_channel();
    let sentry = Sentry::new(
        crate::config::Config {
            ethereum,
            ..Default::default()
        },
        String::new(),
        beacon,
        vec![Arc::new(Emitted(emitted))],
    );
    (watcher_on(network, config, rpc, sentry).await, rx)
}

struct Tx {
    hash: String,
    data: Value,
    raw: String,
}

fn transactions() -> Vec<Tx> {
    let cases: Vec<Value> =
        serde_json::from_str(include_str!("../testdata/mempool_transactions.json")).unwrap();
    cases
        .into_iter()
        .map(|c| Tx {
            hash: c["input"]["hash"].as_str().unwrap().to_string(),
            raw: c["raw"].as_str().unwrap().to_string(),
            data: c["input"].clone(),
        })
        .collect()
}

async fn within<F: Future>(fut: F) -> F::Output {
    tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .expect("timed out")
}

fn drain(emitted: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
    std::iter::from_fn(|| emitted.try_recv().ok()).collect()
}

struct HeldRpc {
    txs: HashMap<String, Value>,
    requested: mpsc::UnboundedSender<()>,
    release: tokio::sync::Semaphore,
}

impl HeldRpc {
    fn router(txs: &[&Tx]) -> (Arc<Self>, axum::Router, mpsc::UnboundedReceiver<()>) {
        let (requested, rx) = mpsc::unbounded_channel();
        let rpc = Arc::new(Self {
            txs: txs.iter().map(|t| (t.hash.clone(), t.data.clone())).collect(),
            requested,
            release: tokio::sync::Semaphore::new(0),
        });
        let router = axum::Router::new()
            .route("/", axum::routing::post(Self::handle))
            .with_state(rpc.clone());
        (rpc, router, rx)
    }

    async fn handle(
        axum::extract::State(rpc): axum::extract::State<Arc<Self>>,
        axum::Json(req): axum::Json<Value>,
    ) -> axum::Json<Value> {
        let Value::Array(calls) = req else {
            panic!("expected a batch request, got {req}");
        };
        rpc.requested.send(()).unwrap();
        rpc.release.acquire().await.unwrap().forget();
        let results = calls
            .iter()
            .map(|call| {
                assert_eq!(call["method"], GET_TRANSACTION_BY_HASH);
                let tx = call["params"][0]
                    .as_str()
                    .and_then(|h| rpc.txs.get(h))
                    .cloned()
                    .unwrap_or(Value::Null);
                json!({"jsonrpc": "2.0", "id": call["id"], "result": tx})
            })
            .collect();
        axum::Json(Value::Array(results))
    }
}

fn manually_batched() -> ExecutionConfig {
    ExecutionConfig {
        tx_pool_content_enabled: false,
        processor_worker_count: 1,
        processing_interval: 3_600_000,
        ..Default::default()
    }
}

#[tokio::test]
async fn data_arriving_while_its_hash_is_fetched_is_emitted_once() {
    let txs = transactions();
    let tx = &txs[0];
    let (rpc, router, mut requested) = HeldRpc::router(&[tx]);
    let (watcher, mut emitted) =
        emitting_watcher("mempool-data-during-fetch", manually_batched(), router).await;
    watcher.start().unwrap();

    watcher.add_pending(tx.hash.clone(), None, "ws_newPendingTransactions");
    let batch = tokio::spawn({
        let watcher = watcher.clone();
        async move { watcher.process_batch().await }
    });
    within(requested.recv()).await;
    watcher.add_pending(
        tx.hash.clone(),
        Some(Arc::new(tx.data.clone())),
        "rpc_txpool_content",
    );
    let first = within(emitted.recv()).await;
    rpc.release.add_permits(1);
    within(batch).await.unwrap();

    let mut all: Vec<String> = first.into_iter().collect();
    all.extend(drain(&mut emitted));
    assert_eq!(all, [tx.raw.as_str()]);
    watcher.stop().await;
}

#[tokio::test]
async fn data_queued_while_its_hash_is_fetched_is_emitted_once() {
    let txs = transactions();
    let (tx, later) = (&txs[0], &txs[1]);
    let (rpc, router, mut requested) = HeldRpc::router(&[tx]);
    let (watcher, mut emitted) =
        emitting_watcher("mempool-data-queued-during-fetch", manually_batched(), router).await;

    watcher.add_pending(tx.hash.clone(), None, "ws_newPendingTransactions");
    let batch = tokio::spawn({
        let watcher = watcher.clone();
        async move { watcher.process_batch().await }
    });
    within(requested.recv()).await;
    watcher.add_pending(
        tx.hash.clone(),
        Some(Arc::new(tx.data.clone())),
        "rpc_txpool_content",
    );
    rpc.release.add_permits(1);
    within(batch).await.unwrap();
    watcher.start().unwrap();
    watcher.add_pending(
        later.hash.clone(),
        Some(Arc::new(later.data.clone())),
        "rpc_txpool_content",
    );

    let mut all = vec![within(emitted.recv()).await.unwrap()];
    while all.last() != Some(&later.raw) {
        all.push(within(emitted.recv()).await.unwrap());
    }
    assert_eq!(all, [tx.raw.as_str(), later.raw.as_str()]);
    watcher.stop().await;
}

#[tokio::test(start_paused = true)]
async fn a_subscription_dropped_after_the_retry_window_is_retried() {
    let (subscribed, mut subscriptions) = mpsc::unbounded_channel();
    let config = ExecutionConfig {
        websocket_enabled: true,
        ws_address: ws_node(subscribed).await,
        tx_pool_content_enabled: false,
        ..Default::default()
    };
    let watcher = watcher_with("mempool-resubscribe", config).await;
    watcher.start().unwrap();

    subscriptions.recv().await.unwrap();
    let again = tokio::time::timeout(Duration::from_mins(20), subscriptions.recv()).await;

    assert!(
        matches!(again, Ok(Some(()))),
        "no new subscription after a 16 minute session dropped"
    );
    watcher.stop().await;
}

async fn processing_watcher(
    network: &str,
    workers: i64,
    txpool: &[&Tx],
) -> (Arc<MempoolWatcher>, mpsc::UnboundedReceiver<String>) {
    let config = ExecutionConfig {
        processor_worker_count: workers,
        ..Default::default()
    };
    processing_watcher_with(network, config, txpool).await
}

async fn processing_watcher_with(
    network: &str,
    config: ExecutionConfig,
    txpool: &[&Tx],
) -> (Arc<MempoolWatcher>, mpsc::UnboundedReceiver<String>) {
    let config = ExecutionConfig {
        tx_pool_content_enabled: false,
        ..config
    };
    let accounts: Map<String, Value> = txpool
        .iter()
        .enumerate()
        .map(|(i, tx)| (format!("0x{i:040x}"), json!({"0": tx.data})))
        .collect();
    let content = json!({"pending": accounts, "queued": {}});
    let rpc = axum::Router::new().route(
        "/",
        axum::routing::post(move |axum::Json(req): axum::Json<Value>| {
            let content = content.clone();
            async move {
                assert_eq!(req["method"], TXPOOL_CONTENT);
                axum::Json(json!({"jsonrpc": "2.0", "id": req["id"], "result": content}))
            }
        }),
    );
    let (watcher, emitted) = emitting_watcher(network, config, rpc).await;
    watcher.start().unwrap();
    (watcher, emitted)
}

fn pending(watcher: &Arc<MempoolWatcher>) -> Vec<(String, Value)> {
    let mut pending: Vec<(String, Value)> = watcher
        .pending
        .lock()
        .iter()
        .map(|(h, r)| (h.clone(), r.tx_data.as_deref().cloned().unwrap()))
        .collect();
    pending.sort_by(|a, b| a.0.cmp(&b.0));
    pending
}

fn counters(network: &str) -> Vec<String> {
    let label = format!("network_id=\"{network}\"");
    xatu_common::metrics::gather_text()
        .lines()
        .filter(|l| {
            (l.starts_with("execution_tx_watcher_received_total")
                || l.starts_with("execution_tx_by_source_total"))
                && l.contains(&label)
        })
        .map(str::to_string)
        .collect()
}

#[tokio::test]
async fn malformed_pending_transactions_are_skipped() {
    let network = "mempool-malformed-pending";
    let watcher = watcher(network).await;

    watcher.fetch_pending().await.unwrap();

    assert_eq!(pending(&watcher), [(hash(1), valid(1)), (hash(2), valid(2))]);
    assert_eq!(watcher.queue_len(), 2);
    assert_eq!(
        counters(network),
        [
            format!(
                "execution_tx_by_source_total{{network_id=\"{network}\",source=\"rpc_eth_pendingTransactions\"}} 2"
            ),
            format!("execution_tx_watcher_received_total{{network_id=\"{network}\"}} 2"),
        ]
    );
}

#[tokio::test]
async fn a_single_configured_worker_processes_transactions() {
    let txs = transactions();
    let (watcher, mut emitted) = processing_watcher("mempool-one-worker", 1, &[]).await;

    watcher.add_pending(
        txs[0].hash.clone(),
        Some(Arc::new(txs[0].data.clone())),
        "rpc_txpool_content",
    );

    assert_eq!(within(emitted.recv()).await.as_deref(), Some(txs[0].raw.as_str()));
    watcher.stop().await;
}

#[tokio::test]
async fn data_found_after_the_hash_is_processed() {
    let txs = transactions();
    let (announced, unannounced) = (&txs[0], &txs[1]);
    let (watcher, mut emitted) =
        processing_watcher("mempool-data-after-hash", 40, &[announced, unannounced]).await;

    watcher.add_pending(announced.hash.clone(), None, "ws_newPendingTransactions");
    watcher.fetch_txpool().await.unwrap();

    let mut all = vec![
        within(emitted.recv()).await.unwrap(),
        within(emitted.recv()).await.unwrap(),
    ];
    all.sort();
    let mut expected = [announced.raw.as_str(), unannounced.raw.as_str()];
    expected.sort_unstable();
    assert_eq!(all, expected);
    watcher.stop().await;
}

#[tokio::test]
async fn malformed_txpool_transactions_are_skipped() {
    let network = "mempool-malformed-txpool";
    let watcher = watcher(network).await;

    watcher.fetch_txpool().await.unwrap();

    assert_eq!(pending(&watcher), [(hash(3), valid(3)), (hash(4), valid(4))]);
    assert_eq!(watcher.queue_len(), 2);
    assert_eq!(
        counters(network),
        [
            format!(
                "execution_tx_by_source_total{{network_id=\"{network}\",source=\"rpc_txpool_content\"}} 2"
            ),
            format!("execution_tx_watcher_received_total{{network_id=\"{network}\"}} 2"),
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn a_txpool_snapshot_larger_than_the_queue_is_emitted_in_full() {
    let network = "mempool-snapshot-over-queue";
    let txs = transactions();
    let snapshot: Vec<&Tx> = txs.iter().collect();
    let config = ExecutionConfig {
        processor_worker_count: 2,
        queue_size: 2,
        ..Default::default()
    };
    let (watcher, mut emitted) = processing_watcher_with(network, config, &snapshot).await;

    watcher.fetch_txpool().await.unwrap();

    let mut all = Vec::new();
    for _ in &snapshot {
        all.push(within(emitted.recv()).await.unwrap());
    }
    all.sort();
    let mut expected: Vec<String> = snapshot.iter().map(|t| t.raw.clone()).collect();
    expected.sort();
    assert_eq!(all, expected);
    let rejections = format!("execution_tx_queue_rejections_total{{network_id=\"{network}\"}}");
    assert!(
        !xatu_common::metrics::gather_text()
            .lines()
            .any(|l| l.starts_with(&rejections) && !l.ends_with(" 0")),
        "transactions were rejected"
    );
    watcher.stop().await;
}
