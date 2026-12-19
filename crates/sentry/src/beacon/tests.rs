use axum::{
    Json, Router,
    extract::{Path, Query},
    response::IntoResponse,
    routing::get,
};
use serde_json::json;
use xatu_common::bytes::hex0x;

use super::*;

const SLOTS_PER_EPOCH: u64 = 16;
const SLOT_MS: u64 = 250;

pub(crate) fn clock_after_genesis(since_genesis: Duration) -> (Clock, u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let genesis_time = now.as_secs() - since_genesis.as_secs();
    let start = std::time::UNIX_EPOCH + Duration::from_secs(genesis_time) + since_genesis;
    (Clock::tokio_from(start), genesis_time)
}

pub(crate) async fn mock_beacon(genesis_time: u64) -> String {
    serve(
        mock_routes(genesis_time)
            .route(
                "/eth/v1/beacon/states/head/committees",
                get(|Query(q): Query<HashMap<String, String>>| async move {
                    let epoch: u64 = q["epoch"].parse().unwrap();
                    let data: Vec<serde_json::Value> = (epoch * SLOTS_PER_EPOCH..(epoch + 1) * SLOTS_PER_EPOCH)
                        .map(|slot| json!({"index": "0", "slot": slot.to_string(), "validators": [slot.to_string()]}))
                        .collect();
                    Json(json!({"execution_optimistic": false, "finalized": false, "data": data}))
                }),
            )
        .route(
                "/eth/v1/validator/duties/proposer/{epoch}",
                get(|Path(epoch): Path<u64>| async move {
                    let data: Vec<serde_json::Value> = (epoch * SLOTS_PER_EPOCH..(epoch + 1) * SLOTS_PER_EPOCH)
                        .map(|slot| json!({"pubkey": mock_proposer_pubkey(slot), "validator_index": slot.to_string(), "slot": slot.to_string()}))
                        .collect();
                    Json(json!({"dependent_root": format!("0x{}", "22".repeat(32)), "execution_optimistic": false, "data": data}))
                }),
            )
    )
    .await
}

pub(crate) fn mock_proposer_pubkey(slot: u64) -> String {
    if slot.is_multiple_of(2) {
        format!("0x{}", "ab".repeat(40))
    } else {
        format!("0x{}", "cd".repeat(48))
    }
}

async fn serve(app: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}")
}

fn mock_routes(genesis_time: u64) -> Router {
    let enr = enr::Enr::builder()
        .build(&enr::k256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap())
        .unwrap()
        .to_base64();
    Router::new()
        .route(
            "/eth/v1/config/spec",
            get(|| async {
                Json(json!({"data": {
                    "SLOT_DURATION_MS": SLOT_MS.to_string(),
                    "SLOTS_PER_EPOCH": SLOTS_PER_EPOCH.to_string(),
                    "DEPOSIT_CHAIN_ID": "1",
                    "FULU_FORK_EPOCH": "0"
                }}))
            }),
        )
        .route(
            "/eth/v1/beacon/genesis",
            get(move || async move {
                Json(json!({"data": {
                    "genesis_time": genesis_time.to_string(),
                    "genesis_validators_root": format!("0x{}", "11".repeat(32)),
                    "genesis_fork_version": "0x00000000"
                }}))
            }),
        )
        .route(
            "/eth/v1/node/version",
            get(|| async { Json(json!({"data": {"version": "mock"}})) }),
        )
        .route(
            "/eth/v1/node/syncing",
            get(|| async {
                Json(json!({"data": {
                    "is_syncing": false, "is_optimistic": false, "el_offline": false,
                    "head_slot": "1", "sync_distance": "0"
                }}))
            }),
        )
        .route(
            "/eth/v1/node/identity",
            get(move || async move { Json(json!({"data": {"enr": enr}})) }),
        )
        .route(
            "/eth/v3/validator/blocks/{slot}",
            get(|| async {
                let spec = types::ForkName::Fulu.make_genesis_spec(types::ChainSpec::mainnet());
                let block = types::BeaconBlock::<Spec, types::BlindedPayload<Spec>>::empty(&spec);
                (
                    [
                        ("Eth-Consensus-Version", "fulu"),
                        ("Eth-Execution-Payload-Blinded", "true"),
                        ("Eth-Execution-Payload-Value", "1"),
                        ("Eth-Consensus-Block-Value", "1"),
                    ],
                    Json(json!({"version": "fulu", "execution_payload_blinded": true, "execution_payload_value": "1", "consensus_block_value": "1", "data": block})),
                )
            }),
        )
        .route(
            "/eth/v2/beacon/blocks/{block_id}",
            get(|Path(block_id): Path<String>| async move {
                if let Some((header, slot)) = heze_block(&block_id) {
                    let mut response = Json(heze_block_json(slot)).into_response();
                    if header {
                        response
                            .headers_mut()
                            .insert("Eth-Consensus-Version", "heze".parse().unwrap());
                    }
                    return response;
                }
                let block = types::SignedBeaconBlock::<Spec>::from_block(types::BeaconBlock::empty(
                    &types::ChainSpec::mainnet(),
                ), bls::Signature::empty()).unwrap();
                Json(json!({"version": "phase0", "execution_optimistic": false, "finalized": false, "data": block}))
                    .into_response()
            }),
        )
}

pub(crate) const HEZE_BLOCK_WITH_HEADER: &str =
    "0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
pub(crate) const HEZE_BLOCK_WITHOUT_HEADER: &str =
    "0xefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef";

fn heze_block(block_id: &str) -> Option<(bool, u64)> {
    match block_id {
        HEZE_BLOCK_WITH_HEADER => Some((true, 1)),
        HEZE_BLOCK_WITHOUT_HEADER => Some((false, 2)),
        _ => None,
    }
}

pub(crate) fn heze_block_json(slot: u64) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ethereum/tests/fixtures/heze/signed_beacon_block.api.json");
    let mut doc: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    doc["data"]["message"]["slot"] = json!(slot.to_string());
    doc
}

#[tokio::test(start_paused = true)]
async fn next_epoch_committees_are_announced_once_after_startup() {
    let (clock, genesis_time) = clock_after_genesis(Duration::from_secs(1000));
    let config = EthereumConfig {
        beacon_node_address: mock_beacon(genesis_time).await,
        override_network_name: "mocknet".to_string(),
        ..Default::default()
    };
    let (beacon, mut duties) = BeaconNode::with_clock(&config, true, false, clock).unwrap();
    beacon.bootstrap().await;
    beacon.spawn_pollers();
    beacon.start_services().await.unwrap();
    let w = beacon.wallclock().unwrap().clone();
    let next = w.current_epoch() + 1;
    let before_next_prefetch =
        w.epoch_start(next).duration_since(w.now()).unwrap_or_default() + Duration::from_millis(1500);
    tokio::time::sleep(before_next_prefetch).await;
    let mut announced = Vec::new();
    while let Ok(update) = duties.try_recv() {
        if let DutyUpdate::Committees(epoch, committees) = update {
            assert_eq!(committees.list.len() as u64, SLOTS_PER_EPOCH);
            announced.push(epoch);
        }
    }
    assert_eq!(
        announced.iter().filter(|e| **e == next).count(),
        1,
        "announced epochs {announced:?}"
    );
    assert!(beacon.attestation_duties(next).is_ok());
}

#[tokio::test(start_paused = true)]
async fn an_epoch_reached_during_a_stall_still_fetches_its_duties() {
    let (clock, genesis_time) = clock_after_genesis(Duration::from_secs(1000));
    let config = EthereumConfig {
        beacon_node_address: mock_beacon(genesis_time).await,
        override_network_name: "mocknet".to_string(),
        ..Default::default()
    };
    let (beacon, mut duties) = BeaconNode::with_clock(&config, false, true, clock).unwrap();
    beacon.bootstrap().await;
    beacon.spawn_pollers();
    beacon.start_services().await.unwrap();
    let w = beacon.wallclock().unwrap().clone();
    let until = |t: std::time::SystemTime| t.duration_since(w.now()).unwrap_or_default();
    let epoch = w.epoch_at(w.now() + Duration::from_secs(1)) + 1;

    tokio::time::sleep(until(w.epoch_start(epoch)).saturating_sub(Duration::from_millis(100))).await;
    tokio::time::advance(
        until(w.slot_start(epoch * SLOTS_PER_EPOCH + 1)) + Duration::from_millis(SLOT_MS / 2),
    )
    .await;
    let fetched = tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(update) = duties.recv().await {
            if let DutyUpdate::Proposers(d) = update
                && d.first().is_some_and(|d| w.epoch_of_slot(d.slot) == epoch)
            {
                return true;
            }
        }
        false
    })
    .await;

    assert_eq!(
        fetched,
        Ok(true),
        "proposer duties of epoch {epoch}, first seen at its second slot"
    );
}

#[test]
fn spec_parses_beacon_api_strings() {
    let raw: HashMap<String, serde_json::Value> = serde_json::from_str(
        r#"{"SECONDS_PER_SLOT":"12","SLOTS_PER_EPOCH":"32","DEPOSIT_CHAIN_ID":"1","GLOAS_FORK_EPOCH":"18446744073709551615","ELECTRA_FORK_EPOCH":"364032"}"#,
    )
    .unwrap();
    let s = ChainSpec::parse(&raw).unwrap();
    assert_eq!(s.seconds_per_slot, Duration::from_secs(12));
    assert_eq!(s.slots_per_epoch, 32);
    assert_eq!(s.deposit_chain_id, 1);
    assert_eq!(s.fork_epochs.get("electra"), Some(&364_032));
    assert!(!s.gloas_active_at(400_000).unwrap());
    assert_eq!(s.gloas_active_at(1).unwrap_err().to_string(), "no active fork");
}

fn genesis_an_hour_ago() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        - 3600
}

async fn started(app: Router, committees: bool, proposers: bool) -> (Arc<BeaconNode>, bool) {
    let config = EthereumConfig {
        beacon_node_address: serve(app).await,
        override_network_name: "mocknet".to_string(),
        ..Default::default()
    };
    let (beacon, _duties) = BeaconNode::new(&config, committees, proposers).unwrap();
    beacon.bootstrap().await;
    beacon.spawn_pollers();
    let ready = tokio::time::timeout(Duration::from_secs(3), beacon.start_services())
        .await
        .is_ok_and(|r| r.is_ok());
    (beacon, ready)
}

#[tokio::test]
async fn duties_are_ready_when_the_node_has_no_committees_endpoint() {
    let (beacon, ready) = started(mock_routes(genesis_an_hour_ago()), true, false).await;
    assert!(ready, "duties did not become ready without a committees endpoint");
    assert!(beacon.synced().is_ok());

    let failing = mock_routes(genesis_an_hour_ago()).route(
        "/eth/v1/beacon/states/head/committees",
        get(|| async { axum::http::StatusCode::SERVICE_UNAVAILABLE }),
    );
    let (beacon, ready) = started(failing, true, false).await;
    assert!(!ready, "duties became ready while committees were failing");
    assert!(beacon.duties_ready().is_err());
}

#[tokio::test]
async fn proposer_duties_keep_the_keys_the_node_reports() {
    let xmss = "0xFCF7A1B2C3D4E5F60718293A4B5C6D7E8F90A1B2C3D4E5F60718293A4B5C4C590123456789ABCDEF";
    let bls =
        "0x93247f2209abcacf57b75a51dafae777f9dd38bc7053d1af526f220a7489a6d3a2753e5f3e8b1cfe39b56f43611df74a";
    let app = mock_routes(genesis_an_hour_ago()).route(
        "/eth/v1/validator/duties/proposer/{epoch}",
        get(move || async move {
            Json(json!({"dependent_root": format!("0x{}", "00".repeat(32)), "execution_optimistic": false, "data": [
                {"pubkey": xmss, "validator_index": "7", "slot": "229"},
                {"pubkey": bls, "validator_index": "9001", "slot": "230"},
            ]}))
        }),
    );
    let (beacon, ready) = started(app, false, true).await;
    assert!(ready);
    beacon.fetch_proposer_duties(7, false).await.unwrap();
    let duties: Vec<(u64, u64, String)> = beacon
        .proposer_duties(7)
        .unwrap()
        .iter()
        .map(|d| (d.slot, d.validator_index, hex0x(&d.pubkey)))
        .collect();
    assert_eq!(
        duties,
        [(229, 7, xmss.to_lowercase()), (230, 9001, bls.to_string())]
    );
}
