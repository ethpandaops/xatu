use serde_json::{Value, json};
use xatu_proto::xatu::DecoratedEvent;

use crate::route::{FlattenError, all, snapshot::Row};

fn event(value: Value) -> DecoratedEvent {
    serde_json::from_value(value).expect("valid DecoratedEvent JSON")
}

fn flatten(table: &str, event: &DecoratedEvent) -> Result<Vec<Row>, FlattenError> {
    let route = all()
        .into_iter()
        .find(|r| r.table_name() == table)
        .expect("route for table");
    assert!(route.should_process(event), "{table} skips the event");
    let mut batch = route.new_batch();
    batch.flatten_to(event)?;
    batch.input().expect("HTTP block");
    batch.native_input().expect("native block");
    Ok(batch.snapshot())
}

fn row(table: &str, event: &DecoratedEvent) -> Row {
    let mut rows = flatten(table, event).expect("valid event");
    assert_eq!(rows.len(), 1, "{table} rows");
    rows.remove(0)
}

fn assert_columns(row: &Row, want: &Value) {
    for (column, value) in want.as_object().expect("object of columns") {
        assert_eq!(row.get(column), Some(value), "column {column}");
    }
}

fn pq_block(name: &str, finalized: bool) -> DecoratedEvent {
    event(json!({
        "event": {"name": name, "date_time": "2027-01-15T08:00:00Z"},
        "meta": {
            "client": {
                "name": "cannon-1",
                "ethereum": {"network": {"name": "pq-devnet-1"}},
                "eth_v2_beacon_block_v2": {
                    "version": "pq",
                    "block_root": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    "finalized_when_requested": finalized,
                    "payload_present": true,
                    "slot": {"number": "10617", "start_date_time": "2027-01-15T07:59:48Z"},
                    "epoch": {"number": "331", "start_date_time": "2027-01-15T07:58:00Z"}
                }
            }
        },
        "eth_v2_beacon_block_v2": {
            "version": "PQ",
            "pq_block": {
                "slot": "10617",
                "proposer_index": "6961",
                "parent_root": "0xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "state_root": "0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
                "body": {
                    "eth1_data": {"block_hash": "0xdddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd", "deposit_root": "0xeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"},
                    "graffiti": "0x6e696d6275732d676574682d3200000000000000000000000000000000000000",
                    "signed_execution_payload_bid": {"message": {"builder_index": "5", "value": "100", "execution_payment": "7"}}
                }
            }
        }
    }))
}

#[test]
fn pq_blocks_fill_the_block_tables_from_their_bid() {
    let block = pq_block("BEACON_API_ETH_V2_BEACON_BLOCK_V2", false);
    assert_columns(
        &row("beacon_api_eth_v2_beacon_block", &block),
        &json!({
            "slot": 10617,
            "proposer_index": 6961,
            "state_root": "0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "block_version": "pq",
            "graffiti_text": "nimbus-geth-2",
            "builder_index": 5,
            "bid_value": 100,
            "execution_payment": 7,
            "execution_payload_block_hash": null,
            "execution_payload_block_number": null,
        }),
    );
    assert_columns(
        &row(
            "canonical_beacon_block",
            &pq_block("BEACON_API_ETH_V2_BEACON_BLOCK_V2", true),
        ),
        &json!({
            "slot": 10617,
            "state_root": "0xcccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
            "eth1_data_block_hash": "0xdddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
            "builder_index": 5,
            "payload_present": true,
        }),
    );
}

#[test]
fn validator_blocks_do_not_take_pq_blocks() {
    let mut block = pq_block("BEACON_API_ETH_V3_VALIDATOR_BLOCK", false);
    if let Some(xatu_proto::xatu::decorated_event::Data::EthV2BeaconBlockV2(b)) = block.data.take() {
        block.data = Some(xatu_proto::xatu::decorated_event::Data::EthV3ValidatorBlock(b));
    }
    let err = flatten("beacon_api_eth_v3_validator_block", &block).expect_err("PQ block");
    assert!(err.is_invalid(), "{err}");
}

fn attester_slashing(version: &str) -> DecoratedEvent {
    let attestation = json!({
        "attesting_indices": ["1", "2"],
        "data": {"slot": "10", "index": "0", "beacon_block_root": "0x01", "source": {"epoch": "1", "root": "0x02"}, "target": {"epoch": "2", "root": "0x03"}}
    });
    event(json!({
        "event": {"name": "BEACON_API_ETH_V2_BEACON_BLOCK_ATTESTER_SLASHING", "date_time": "2027-01-15T08:00:00Z"},
        "meta": {
            "client": {
                "name": "cannon-1",
                "ethereum": {"network": {"name": "pq-devnet-1"}},
                "eth_v2_beacon_block_attester_slashing": {"block": {
                    "version": version,
                    "root": "0xbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                    "slot": {"number": "10617", "start_date_time": "2027-01-15T07:59:48Z"},
                    "epoch": {"number": "331", "start_date_time": "2027-01-15T07:58:00Z"}
                }}
            }
        },
        "eth_v2_beacon_block_attester_slashing": {"attestation_1": attestation, "attestation_2": attestation}
    }))
}

#[test]
fn pq_attester_slashings_carry_no_signature() {
    assert_columns(
        &row(
            "canonical_beacon_block_attester_slashing",
            &attester_slashing("pq"),
        ),
        &json!({"block_version": "pq", "attestation_1_signature": "", "attestation_1_attesting_indices": [1, 2]}),
    );
    let err = flatten(
        "canonical_beacon_block_attester_slashing",
        &attester_slashing("gloas"),
    )
    .expect_err("unsigned gloas attestation");
    assert!(err.is_invalid(), "{err}");
}

#[test]
fn gossip_aggregates_carry_their_original_index_and_message_sizes() {
    let aggregate = |additional: Value| {
        event(json!({
            "event": {"name": "LIBP2P_TRACE_GOSSIPSUB_AGGREGATE_AND_PROOF", "date_time": "2027-01-15T08:00:00Z"},
            "meta": {"client": {
                "name": "mimicry-1",
                "ethereum": {"network": {"name": "pq-devnet-1"}},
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
