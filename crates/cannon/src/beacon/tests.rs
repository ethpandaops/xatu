use bls::Signature;
use eth2::Timeouts;
use sensitive_url::SensitiveUrl;
use types::{BeaconBlock, EthSpec, ForkName, SignedBeaconBlock, Slot, Transactions};

use super::{blobs::fetch_blobs, blocks::transactions_mut, states::MAX_BEACON_STATE_SSZ_SIZE, *};

#[test]
fn max_blobs_per_block_follows_the_forks_and_blob_schedule() {
    let raw: HashMap<String, Value> = serde_json::from_value(serde_json::json!({
        "DENEB_FORK_EPOCH": "1",
        "ELECTRA_FORK_EPOCH": "10",
        "FULU_FORK_EPOCH": "20",
        "MAX_BLOBS_PER_BLOCK": "6",
        "MAX_BLOBS_PER_BLOCK_ELECTRA": "9",
        "BLOB_SCHEDULE": [
            { "EPOCH": "30", "MAX_BLOBS_PER_BLOCK": "21" },
            { "EPOCH": "25", "MAX_BLOBS_PER_BLOCK": "15" },
        ],
    }))
    .unwrap_or_default();
    let mut spec = ChainSpec::mainnet();
    set_fork_epochs(&mut spec, &raw);
    let meta = Metadata {
        spec: Arc::new(spec),
        raw,
        slots_per_epoch: 32,
        epochs_per_sync_committee_period: 256,
        sync_committee_size: 512,
        deposit_chain_id: 1,
    };
    let max = |epoch| meta.max_blobs_per_block(Epoch::new(epoch));
    assert_eq!(
        [max(0), max(1), max(10), max(20), max(25), max(29), max(30)],
        [None, Some(6), Some(9), Some(9), Some(15), Some(15), Some(21)]
    );
}

fn syncing(is_syncing: bool, head_slot: u64, current_slot: u64) -> SyncingData {
    SyncingData {
        is_syncing,
        is_optimistic: false,
        el_offline: false,
        head_slot: Slot::new(head_slot),
        sync_distance: Slot::new(current_slot - head_slot),
    }
}

#[tokio::test]
async fn blobs_are_read_as_json_when_the_node_refuses_ssz() {
    use axum::{
        Router,
        http::{HeaderMap, StatusCode, header::ACCEPT},
        routing::get,
    };
    let size = E::bytes_per_blob();
    let blob = |byte: u8| format!("0x{}", alloy_primitives::hex::encode(vec![byte; size]));
    let body = serde_json::json!({ "data": [blob(1), blob(2)] }).to_string();
    let app = Router::new().route(
        "/eth/v1/beacon/blobs/{block}",
        get(move |headers: HeaderMap| async move {
            if headers
                .get(ACCEPT)
                .is_some_and(|v| v.as_bytes().starts_with(b"application/octet-stream"))
            {
                (
                    StatusCode::BAD_REQUEST,
                    r#"{"code":400,"message":"Too many elements for this collection type"}"#.to_string(),
                )
            } else {
                (StatusCode::OK, body)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = BeaconNodeHttpClient::new(
        SensitiveUrl::parse(&format!("http://{addr}")).unwrap(),
        Timeouts::set_all(Duration::from_secs(5)),
    );
    let blobs = fetch_blobs(&client, "11718177").await.unwrap();
    assert_eq!(blobs, vec![vec![1; size], vec![2; size]]);
}

async fn mock_node(spec: Value) -> String {
    use axum::{Json, Router, routing::get};
    use serde_json::json;
    let app = Router::new()
        .route(
            "/eth/v1/config/spec",
            get(move || async move { Json(json!({ "data": spec })) }),
        )
        .route(
            "/eth/v1/beacon/genesis",
            get(|| async {
                Json(json!({"data": {
                    "genesis_time": "1000",
                    "genesis_validators_root": format!("0x{}", "11".repeat(32)),
                    "genesis_fork_version": "0x00000000"
                }}))
            }),
        )
        .route(
            "/eth/v1/node/version",
            get(|| async { Json(json!({"data": {"version": "Lighthouse/v8.3.3"}})) }),
        )
        .route(
            "/eth/v2/debug/beacon/states/{state}",
            get(|| async {
                axum::response::Response::builder()
                    .header("Eth-Consensus-Version", "phase0")
                    .header("Content-Length", (MAX_BEACON_STATE_SSZ_SIZE + 1).to_string())
                    .body(axum::body::Body::from_stream(futures::stream::pending::<
                        std::result::Result<Vec<u8>, std::io::Error>,
                    >()))
                    .unwrap()
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn slot_times_follow_slot_duration_ms_when_seconds_per_slot_is_absent() {
    let address = mock_node(serde_json::json!({
        "SLOT_DURATION_MS": "6000",
        "SLOTS_PER_EPOCH": "32",
        "DEPOSIT_CHAIN_ID": "7",
    }))
    .await;
    let beacon = BeaconNode::new(
        "test",
        &BeaconConfig {
            address,
            ..Default::default()
        },
        &BlockArchiveConfig::default(),
        "devnet",
    )
    .unwrap();

    tokio::time::timeout(Duration::from_secs(5), beacon.start())
        .await
        .unwrap()
        .unwrap();

    assert_eq!(beacon.slot_start(3), Duration::from_secs(1018));
    assert_eq!(
        beacon.meta().unwrap().spec.get_slot_duration(),
        Duration::from_secs(6)
    );
}

#[tokio::test]
async fn oversized_beacon_states_are_refused_before_reading_them() {
    let address = mock_node(serde_json::json!({
        "SECONDS_PER_SLOT": "12",
        "SLOTS_PER_EPOCH": "32",
        "DEPOSIT_CHAIN_ID": "7",
    }))
    .await;
    let beacon = BeaconNode::new(
        "test",
        &BeaconConfig {
            address,
            ..Default::default()
        },
        &BlockArchiveConfig::default(),
        "devnet",
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), beacon.start())
        .await
        .unwrap()
        .unwrap();

    let err = tokio::time::timeout(Duration::from_secs(5), beacon.phase0_state("0"))
        .await
        .unwrap()
        .err()
        .map(|e| e.to_string());

    assert_eq!(
        err,
        Some(format!(
            "beacon state 0 is larger than {MAX_BEACON_STATE_SSZ_SIZE} bytes"
        ))
    );
}

#[tokio::test]
async fn stop_ends_the_background_loops() {
    let address = mock_node(serde_json::json!({
        "SECONDS_PER_SLOT": "12",
        "SLOTS_PER_EPOCH": "32",
        "DEPOSIT_CHAIN_ID": "7",
    }))
    .await;
    let beacon = BeaconNode::new(
        "test",
        &BeaconConfig {
            address,
            ..Default::default()
        },
        &BlockArchiveConfig::default(),
        "devnet",
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), beacon.start())
        .await
        .unwrap()
        .unwrap();
    assert!(Arc::strong_count(&beacon) > 1);

    beacon.stop().await;

    assert_eq!(Arc::strong_count(&beacon), 1);
}

#[test]
fn sync_gate_passes_empty_slots_and_blocks_syncing_or_stalled_nodes() {
    let gate = |is_syncing, head, current| {
        sync_gate(&syncing(is_syncing, head, current), current).map_err(|e| e.to_string())
    };
    assert_eq!(gate(false, 4_506_790, 4_506_795), Ok(()));
    assert_eq!(gate(true, 4_506_790, 4_506_793), Ok(()));
    assert_eq!(
        gate(true, 4_506_790, 4_506_794),
        Err("beacon node is not synced".to_string())
    );
    assert_eq!(gate(false, 100, 132), Ok(()));
    assert_eq!(
        gate(false, 100, 133),
        Err("beacon node is too far behind head, head slot is 100, current slot is 133".to_string())
    );
}

#[test]
fn block_root_matches_canonical_root_for_every_fork() {
    let txs: Vec<Vec<u8>> = vec![
        vec![],
        vec![1],
        vec![2; 31],
        vec![3; 32],
        vec![4; 33],
        vec![5; 1000],
    ];
    for fork in ForkName::list_all() {
        let spec = fork.make_genesis_spec(ChainSpec::mainnet());
        let mut block = SignedBeaconBlock::from_block(BeaconBlock::<E>::empty(&spec), Signature::empty());
        if let Some(list) = transactions_mut(&mut block) {
            *list =
                Transactions::<E>::new(txs.iter().map(|t| t.clone().try_into().unwrap()).collect()).unwrap();
        }
        let original = block.clone();
        assert_eq!(block_root(&mut block), original.canonical_root(), "{fork}");
        assert_eq!(block, original, "{fork}");
    }
}

#[tokio::test]
async fn a_full_envelope_cache_keeps_the_archive_window_just_read() {
    let archive = BlockArchiveConfig {
        enabled: true,
        url: "http://127.0.0.1:9".into(),
        range_slots: 256,
        ..BlockArchiveConfig::default()
    };
    let node = BeaconNode::new(
        "mock",
        &BeaconConfig {
            address: "http://127.0.0.1:9".into(),
            block_cache_size: 256,
            ..BeaconConfig::default()
        },
        &archive,
        "mocknet",
    )
    .unwrap();
    for window in 0..3u64 {
        let slots = window * 256..(window + 1) * 256;
        for slot in slots.clone() {
            node.envelopes.insert(slot.to_string(), None).await;
        }
        node.envelopes.run_pending_tasks().await;
        let cached = slots
            .filter(|s| node.envelopes.contains_key(&s.to_string()))
            .count();
        assert_eq!(cached, 256, "window {window}");
    }
}
