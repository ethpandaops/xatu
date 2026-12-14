use serde_json::{Value, json};
use xatu_proto::xatu::DecoratedEvent;

use crate::route::{all, snapshot::Row};

fn event(value: Value) -> DecoratedEvent {
    serde_json::from_value(value).expect("valid DecoratedEvent JSON")
}

fn row(table: &str, event: &DecoratedEvent) -> Row {
    let route = all()
        .into_iter()
        .find(|r| r.table_name() == table)
        .expect("route for table");
    assert!(route.should_process(event), "{table} skips the event");
    let mut batch = route.new_batch();
    batch.flatten_to(event).expect("valid event");
    batch.input().expect("HTTP block");
    batch.native_input().expect("native block");
    let mut rows = batch.snapshot();
    assert_eq!(rows.len(), 1, "{table} rows");
    rows.remove(0)
}

fn assert_columns(row: &Row, want: &Value) {
    for (column, value) in want.as_object().expect("object of columns") {
        assert_eq!(row.get(column), Some(value), "column {column}");
    }
}

#[test]
fn a_canonical_gloas_block_carries_the_payload_the_chain_applied() {
    let block = |additional: Value| {
        event(json!({
            "event": {"name": "BEACON_API_ETH_V2_BEACON_BLOCK_V2", "date_time": "2027-01-15T08:00:00Z"},
            "meta": {"client": {
                "name": "cannon-1",
                "ethereum": {"network": {"name": "sepolia"}},
                "eth_v2_beacon_block_v2": additional
            }},
            "eth_v2_beacon_block_v2": {"version": "GLOAS", "gloas_block": {
                "slot": "11537724",
                "proposer_index": "9",
                "parent_root": "0x01",
                "state_root": "0x02",
                "body": {
                    "eth1_data": {"block_hash": "0x03", "deposit_root": "0x04"},
                    "signed_execution_payload_bid": {"message": {
                        "block_hash": "0x5b1e428772b095189feb41903822acd0ef8740204329220f0afa180016d5a4a2",
                        "parent_block_hash": "0x53b8a04a3955881ff0c430229b7b943a1a8149d415d7902b51de47855d2de182",
                        "builder_index": "4",
                        "value": "1000"
                    }}
                }
            }}
        }))
    };
    let additional = json!({
        "epoch": {"number": "360553", "start_date_time": "2026-11-09T05:00:00Z"},
        "slot": {"number": "11537724", "start_date_time": "2026-11-09T05:01:00Z"},
        "version": "gloas",
        "block_root": "0x05",
        "finalized_when_requested": true,
        "payload_present": false
    });
    let mut applied = additional.clone();
    if let Some(a) = applied.as_object_mut() {
        a.insert("payload_present".into(), json!(true));
        a.insert("transactions_count".into(), json!("3"));
        a.insert(
            "execution_payload".into(),
            json!({
                "block_hash": "0x5b1e428772b095189feb41903822acd0ef8740204329220f0afa180016d5a4a2",
                "parent_hash": "0x53b8a04a3955881ff0c430229b7b943a1a8149d415d7902b51de47855d2de182",
                "block_number": "12094136",
                "fee_recipient": "0x00000000000000000000000000000000000000Aa",
                "state_root": "0x06",
                "gas_limit": "60000000",
                "gas_used": "21000",
                "base_fee_per_gas": "7",
                "blob_gas_used": "131072",
                "excess_blob_gas": "0",
                "slot_number": "11537724"
            }),
        );
    }
    assert_columns(
        &row("canonical_beacon_block", &block(applied)),
        &json!({
            "payload_present": true,
            "execution_payload_block_hash": "0x5b1e428772b095189feb41903822acd0ef8740204329220f0afa180016d5a4a2",
            "execution_payload_parent_hash": "0x53b8a04a3955881ff0c430229b7b943a1a8149d415d7902b51de47855d2de182",
            "execution_payload_block_number": 12_094_136,
            "execution_payload_fee_recipient": "0x00000000000000000000000000000000000000Aa",
            "execution_payload_gas_used": 21000,
            "execution_payload_base_fee_per_gas": "7",
            "execution_payload_blob_gas_used": 131_072,
            "execution_payload_slot_number": 11_537_724,
            "execution_payload_transactions_count": 3,
        }),
    );
    assert_columns(
        &row("canonical_beacon_block", &block(additional)),
        &json!({
            "payload_present": false,
            "builder_index": 4,
            "execution_payload_block_hash": null,
            "execution_payload_block_number": null,
            "execution_payload_gas_used": null,
            "execution_payload_transactions_count": null,
        }),
    );
}

#[test]
fn gossip_aggregates_carry_their_original_index_and_message_sizes() {
    let aggregate = |additional: Value| {
        event(json!({
            "event": {"name": "LIBP2P_TRACE_GOSSIPSUB_AGGREGATE_AND_PROOF", "date_time": "2027-01-15T08:00:00Z"},
            "meta": {"client": {
                "name": "mimicry-1",
                "ethereum": {"network": {"name": "mainnet"}},
                "libp2p_trace_gossipsub_aggregate_and_proof": additional
            }},
            "libp2p_trace_gossipsub_aggregate_and_proof": {"message": {
                "aggregator_index": "4",
                "aggregate": {"data": {"slot": "10", "index": "0", "original_data_index": "3"}}
            }}
        }))
    };
    let additional = json!({
        "epoch": {"number": "0"},
        "slot": {"number": "10"},
        "wallclock_epoch": {"number": "0"},
        "wallclock_slot": {"number": "10"},
        "propagation": {"slot_start_diff": "5"},
        "metadata": {"peer_id": "16Uiu2"},
        "topic": "/eth2/00000000/beacon_aggregate_and_proof/ssz_snappy"
    });
    let mut sized = additional.clone();
    if let Some(a) = sized.as_object_mut() {
        a.insert("message_size_compressed".into(), json!(120));
        a.insert("message_size_uncompressed".into(), json!(300));
        a.insert("message_size_source".into(), json!(""));
    }
    assert_columns(
        &row("libp2p_gossipsub_aggregate_and_proof", &aggregate(sized)),
        &json!({
            "attestation_data_index": 3,
            "message_size_compressed": 120,
            "message_size_uncompressed": 300,
            "message_size_source": "",
        }),
    );
    assert_columns(
        &row("libp2p_gossipsub_aggregate_and_proof", &aggregate(additional)),
        &json!({"message_size_compressed": null, "message_size_source": null}),
    );
}

fn beacon_block(version: &str, eth1_data: Option<Value>) -> DecoratedEvent {
    let mut body = json!({"randao_reveal": "0x01", "graffiti": "0x02"});
    if let Some(eth1) = eth1_data {
        body["eth1_data"] = eth1;
    }
    event(json!({
        "event": {"name": "BEACON_API_ETH_V2_BEACON_BLOCK_V2", "date_time": "2027-01-15T08:00:00Z"},
        "meta": {"client": {
            "name": "cannon-1",
            "ethereum": {"network": {"name": "hegota"}},
            "BEACON_API_ETH_V2_BEACON_BLOCK_V2": {
                "version": version,
                "block_root": format!("0x{}", "aa".repeat(32)),
                "slot": {"number": "64", "start_date_time": "2027-01-15T08:00:00Z"},
                "epoch": {"number": "2", "start_date_time": "2027-01-15T08:00:00Z"},
                "finalized_when_requested": true
            }
        }},
        "BEACON_API_ETH_V2_BEACON_BLOCK_V2": {
            "version": "HEZE",
            "GLOAS": {
                "slot": "64",
                "proposer_index": "7",
                "parent_root": format!("0x{}", "bb".repeat(32)),
                "state_root": format!("0x{}", "cc".repeat(32)),
                "body": body
            }
        }
    }))
}

#[test]
fn heze_blocks_are_canonical_without_eth1_data_and_other_blocks_need_it() {
    assert_columns(
        &row("canonical_beacon_block", &beacon_block("heze", None)),
        &json!({
            "block_version": "heze",
            "slot": 64,
            "eth1_data_block_hash": "\0".repeat(66),
            "eth1_data_deposit_root": "\0".repeat(66),
        }),
    );
    let gloas = beacon_block("gloas", None);
    let route = all()
        .into_iter()
        .find(|r| r.table_name() == "canonical_beacon_block")
        .expect("route for table");
    let err = route
        .new_batch()
        .flatten_to(&gloas)
        .expect_err("gloas blocks need eth1 data");
    assert!(err.to_string().contains("nil Eth1Data"), "{err}");
    let eth1 = json!({"deposit_root": format!("0x{}", "dd".repeat(32)), "deposit_count": "3", "block_hash": format!("0x{}", "ee".repeat(32))});
    assert_columns(
        &row("canonical_beacon_block", &beacon_block("gloas", Some(eth1))),
        &json!({"eth1_data_block_hash": format!("0x{}", "ee".repeat(32))}),
    );
}

#[test]
fn heze_pq_registration_requests_write_their_tables() {
    let request = |name: &str, payload: Value| {
        event(json!({
            "event": {"name": name, "date_time": "2027-01-15T08:00:00Z"},
            "meta": {"client": {
                "name": "cannon-1",
                "ethereum": {"network": {"name": "hegota"}},
                name: {
                    "block": {
                        "slot": {"number": "65", "start_date_time": "2027-01-15T08:00:12Z"},
                        "epoch": {"number": "2", "start_date_time": "2027-01-15T08:00:00Z"},
                        "version": "heze",
                        "root": format!("0x{}", "aa".repeat(32))
                    },
                    "position_in_block": "1",
                    "block_number": "900",
                    "block_hash": format!("0x{}", "bb".repeat(32))
                }
            }},
            name: payload
        }))
    };
    let address = "0x00000000000000000000000000000000000000AB";
    let pubkey = format!("0x{}", "cc".repeat(48));
    assert_columns(
        &row(
            "canonical_beacon_block_execution_request_validator_pq_registration",
            &request(
                "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_VALIDATOR_PQ_REGISTRATION",
                json!({"source_address": address, "validator_pubkey": pubkey, "pq_data": format!("0x{}", "dd".repeat(64))}),
            ),
        ),
        &json!({
            "slot": 65,
            "block_version": "heze",
            "block_number": 900,
            "position_in_block": 1,
            "source_address": address,
            "validator_pubkey": pubkey,
            "pq_data": format!("0x{}", "dd".repeat(64)),
            "meta_network_name": "hegota",
        }),
    );
    assert_columns(
        &row(
            "canonical_beacon_block_execution_request_builder_pq_registration",
            &request(
                "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_PQ_REGISTRATION",
                json!({"source_address": address, "builder_pubkey": pubkey, "pq_data": format!("0x{}", "ee".repeat(32))}),
            ),
        ),
        &json!({
            "block_hash": format!("0x{}", "bb".repeat(32)),
            "builder_pubkey": pubkey,
            "pq_data": format!("0x{}", "ee".repeat(32)),
        }),
    );
}
