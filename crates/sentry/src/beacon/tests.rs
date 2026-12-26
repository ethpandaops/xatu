use axum::{
    Json, Router,
    extract::{Path, Query},
    routing::{get, post},
};
use serde_json::json;

use super::*;

const SLOTS_PER_EPOCH: u64 = 16;
const SLOT_MS: u64 = 250;
const COMMITTEES_PER_SLOT: u64 = 2;
pub(crate) const GLOAS_SLOT: u64 = 1_000_000 * SLOTS_PER_EPOCH;

pub(crate) fn validator(slot: u64, committee: u64, position: u64) -> u64 {
    slot * 100 + committee * 10 + position
}

pub(crate) fn clock_after_genesis(since_genesis: Duration) -> (Clock, u64) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let genesis_time = now.as_secs() - since_genesis.as_secs();
    let start = std::time::UNIX_EPOCH + Duration::from_secs(genesis_time) + since_genesis;
    (Clock::tokio_from(start), genesis_time)
}

pub(crate) async fn mock_beacon(genesis_time: u64) -> String {
    let enr = enr::Enr::builder()
        .build(&enr::k256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap())
        .unwrap()
        .to_base64();
    let committees = |Query(q): Query<HashMap<String, String>>| async move {
        let epoch: u64 = q["epoch"].parse().unwrap();
        let data: Vec<serde_json::Value> = (epoch * SLOTS_PER_EPOCH..(epoch + 1) * SLOTS_PER_EPOCH)
            .flat_map(|slot| {
                (0..COMMITTEES_PER_SLOT).map(move |index| {
                    let validators = [0, 1].map(|position| validator(slot, index, position).to_string());
                    json!({"index": index.to_string(), "slot": slot.to_string(), "validators": validators})
                })
            })
            .collect();
        Json(json!({"execution_optimistic": false, "finalized": false, "data": data}))
    };
    let app = Router::new()
        .route(
            "/eth/v1/config/spec",
            get(|| async {
                Json(json!({"data": {
                    "SLOT_DURATION_MS": SLOT_MS.to_string(),
                    "SLOTS_PER_EPOCH": SLOTS_PER_EPOCH.to_string(),
                    "DEPOSIT_CHAIN_ID": "1",
                    "FULU_FORK_EPOCH": "0",
                    "GLOAS_FORK_EPOCH": (GLOAS_SLOT / SLOTS_PER_EPOCH).to_string()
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
        .route("/eth/v1/beacon/states/head/committees", get(committees))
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
            "/eth/v4/validator/blocks/{slot}",
            post(|Path(slot): Path<u64>| async move {
                let mut block = <types::BeaconBlockGloas<Spec> as types::EmptyBlock>::empty(&types::ChainSpec::mainnet());
                block.slot = types::Slot::new(slot);
                let mut envelope = types::ExecutionPayloadEnvelope::<Spec>::empty();
                envelope.payload.block_number = 4_265_200;
                envelope.payload.gas_limit = 300_000_000;
                envelope.payload.gas_used = 21_000;
                envelope.payload.transactions = vec![vec![1; 3].try_into().unwrap(), vec![2; 4].try_into().unwrap()].try_into().unwrap();
                let included = slot == GLOAS_SLOT;
                let data = if included {
                    json!({"block": block, "execution_payload_envelope": envelope, "kzg_proofs": [], "blobs": []})
                } else {
                    json!(block)
                };
                Json(json!({"version": "gloas", "consensus_block_value": "1", "execution_payload_value": "2", "execution_payload_included": included, "data": data}))
            }),
        )
        .route(
            "/eth/v1/validator/duties/proposer/{epoch}",
            get(|Path(epoch): Path<u64>| async move {
                let data: Vec<serde_json::Value> = (epoch * SLOTS_PER_EPOCH..(epoch + 1) * SLOTS_PER_EPOCH)
                    .map(|slot| json!({"pubkey": format!("0x{}", "aa".repeat(48)), "validator_index": slot.to_string(), "slot": slot.to_string()}))
                    .collect();
                Json(json!({"dependent_root": format!("0x{}", "22".repeat(32)), "execution_optimistic": false, "data": data}))
            }),
        )
        .route(
            "/eth/v2/beacon/blocks/{block_id}",
            get(|| async {
                let block = types::SignedBeaconBlock::<Spec>::from_block(
                    types::BeaconBlock::empty(&types::ChainSpec::mainnet()),
                    bls::Signature::empty(),
                );
                Json(json!({"version": "phase0", "execution_optimistic": false, "finalized": false, "data": block}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await });
    format!("http://{addr}")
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
            assert_eq!(
                committees.list.len() as u64,
                SLOTS_PER_EPOCH * COMMITTEES_PER_SLOT
            );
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
                && d.first()
                    .is_some_and(|d| w.epoch_of_slot(d.slot.as_u64()) == epoch)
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
