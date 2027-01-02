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

fn meta() -> Value {
    json!({
        "client": {
            "name": "sentry-1",
            "ethereum": {"network": {"name": "pq-devnet-1"}},
            "labels": {"b": "2", "a": "1"}
        }
    })
}

fn envelope() -> Value {
    json!({
        "node_id": "node-a",
        "service_name": "lighthouse-bn",
        "process_id": "11111111-1111-4111-8111-111111111111",
        "event_seq": "7",
        "context_id": "ctx-a",
        "mode": "production",
        "schema_version": "eth.telemetry/0.5"
    })
}

fn aggregate_processed(data: &Value) -> DecoratedEvent {
    let mut payload = json!({"envelope": envelope()});
    if let (Some(p), Some(d)) = (payload.as_object_mut(), data.as_object()) {
        p.extend(d.clone());
    }
    event(json!({
        "event": {"name": "OTEL_PQ_AGGREGATE_PROCESSED", "date_time": "2027-01-15T08:00:00.123456789Z"},
        "meta": meta(),
        "otel_pq_aggregate_processed": payload
    }))
}

#[test]
fn pq_telemetry_times_keep_nanoseconds_and_their_nulls() {
    let row = row(
        "otel_pq_aggregate_processed",
        &aggregate_processed(&json!({
            "message": {"topic": "/eth2/00000000/beacon_aggregate_and_proof/ssz_snappy", "gossip_id": "0xab"},
            "metadata_status": "decoded",
            "vote": {"slot": "12", "attestation_data_root": "", "aggregation_bits": {"bit_length": "64", "ssz": "0x01"}},
            "queued": {"time": {"process_id": "p", "unix_ns": "1800000000123456789", "mono_ns": "5"}, "missing": ""},
            "started": {"time": {"process_id": "p"}},
            "finished": {"missing": "not_exposed"},
            "submitted": {"time": {"process_id": "p"}},
            "admission": {"outcome": "accepted", "at": {"time": {"unix_ns": "1800000000000000001"}}},
            "closed": {"at": {"process_id": "", "mono_ns": "9"}, "cause": "accepted"}
        })),
    );
    assert_columns(
        &row,
        &json!({
            "event_date_time": 1_800_000_000_123_456_789_i64,
            "node_id": "node-a",
            "event_seq": 7,
            "message_gossip_id": "0xab",
            "vote_slot": 12,
            "vote_attestation_data_root": null,
            "vote_aggregation_bits_bit_length": 64,
            "vote_aggregation_bits_ssz": "0x01",
            "vote_committee_index": null,
            "queued_date_time": 1_800_000_000_123_456_789_i64,
            "queued_mono_ns": 5,
            "queued_process_id": "p",
            "started_date_time": 0,
            "started_mono_ns": null,
            "finished_date_time": null,
            "finished_missing": "not_exposed",
            "submitted_date_time": null,
            "submitted_process_id": "p",
            "admission_outcome": "accepted",
            "admission_date_time": 1_800_000_000_000_000_001_i64,
            "admission_process_id": null,
            "closed_date_time": null,
            "closed_mono_ns": 9,
            "closed_process_id": null,
            "closed_cause": "accepted",
            "outcome": null,
            "meta_network_name": "pq-devnet-1",
        }),
    );
}

#[test]
fn telemetry_events_without_identity_or_in_range_times_are_invalid() {
    let missing_seq = {
        let mut ev = aggregate_processed(&json!({}));
        if let Some(xatu_proto::xatu::decorated_event::Data::OtelPqAggregateProcessed(p)) = ev.data.as_mut() {
            p.envelope.as_mut().expect("envelope").event_seq = None;
        }
        ev
    };
    let beyond_range = aggregate_processed(&json!({
        "admission": {"at": {"time": {"unix_ns": "9223372036854775808"}}}
    }));
    let without_event = DecoratedEvent {
        event: None,
        ..aggregate_processed(&json!({}))
    };
    for ev in [missing_seq, beyond_range, without_event] {
        let err = flatten("otel_pq_aggregate_processed", &ev).expect_err("invalid event");
        assert!(err.is_invalid(), "{err}");
    }
}

#[test]
fn cl_context_reads_the_last_coverage_of_each_object_kind() {
    let row = row(
        "otel_cl_context",
        &event(json!({
            "event": {"name": "OTEL_CL_CONTEXT", "date_time": "2027-01-15T08:00:00Z"},
            "meta": meta(),
            "otel_cl_context": {
                "envelope": envelope(),
                "genesis_validators_root": "0x11",
                "genesis_time_unix_seconds": "1795788000",
                "coverage": [
                    {"object_kind": "beacon_block", "import_hook": {"status": "first"}},
                    {"object_kind": "execution_payload_envelope", "import_hook": {"status": "observed", "description": "import"}, "receive_sources": ["gossip", "rpc"]},
                    {"object_kind": "beacon_block", "import_hook": {"status": "observed"}, "handoff": {"status": "unavailable"}}
                ]
            }
        })),
    );
    assert_columns(
        &row,
        &json!({
            "genesis_date_time": 1_795_788_000,
            "block_import_status": "observed",
            "block_handoff_status": "unavailable",
            "block_receive_sources": [],
            "envelope_import_status": "observed",
            "envelope_import_description": "import",
            "envelope_receive_sources": ["gossip", "rpc"],
        }),
    );
}

#[test]
fn pq_traffic_buckets_keep_their_unknown_counts() {
    let row = row(
        "otel_pq_aggregate_traffic",
        &event(json!({
            "event": {"name": "OTEL_PQ_AGGREGATE_TRAFFIC", "date_time": "2027-01-15T08:00:00Z"},
            "meta": meta(),
            "otel_pq_aggregate_traffic": {
                "envelope": envelope(),
                "window_start": {"unix_ns": "1800000000000000000", "mono_ns": "3"},
                "bucket_ns": "1000000000",
                "buckets": [
                    {"rx": {"payload_bytes": "10", "message_copies": "1"}, "tx": {"missing": "not_exposed"}},
                    {"rx": {"payload_bytes": "0"}}
                ]
            }
        })),
    );
    assert_columns(
        &row,
        &json!({
            "window_start_date_time": 1_800_000_000_000_000_000_i64,
            "buckets_rx_payload_bytes": [10, 0],
            "buckets_rx_message_copies": [1, null],
            "buckets_tx_payload_bytes": [null, null],
            "buckets_tx_missing": ["not_exposed", ""],
        }),
    );
}

#[test]
fn metric_points_take_their_time_value_and_sorted_attributes() {
    let row = row(
        "otel_metrics_sum",
        &event(json!({
            "event": {"name": "OTEL_METRICS_SUM", "date_time": "2027-01-15T08:00:00Z"},
            "meta": meta(),
            "otel_metrics_sum": {
                "metric": {
                    "process_id": "p",
                    "scope_name": "lighthouse.eth.telemetry",
                    "name": "eth.cl.gossip.io",
                    "unit": "By",
                    "attributes": {"network.io.direction": "receive", "eth.cl.gossip.category": "attestation"},
                    "start_time_unix_ns": "1",
                    "time_unix_ns": "1800000000000000002",
                    "flags": 1
                },
                "as_int": "-5",
                "aggregation_temporality": "delta",
                "is_monotonic": true
            }
        })),
    );
    assert_columns(
        &row,
        &json!({
            "event_date_time": 1_800_000_000_000_000_002_i64,
            "start_date_time": 1,
            "metric_name": "eth.cl.gossip.io",
            "value": -5.0,
            "is_monotonic": true,
            "flags": 1,
            "attributes": {"eth.cl.gossip.category": "attestation", "network.io.direction": "receive"},
        }),
    );
}

#[test]
fn optional_traffic_coverage_distinguishes_omitted_directions_and_methods() {
    let mut payload = json!({
        "envelope": {"process_id": "p", "event_seq": "1"},
        "stream_io": {
            "rx": {"status": "observed", "hook": "read", "dispatch_before_hook": "mux"},
            "tx": {"status": "not_exposed", "hook": "unknown", "dispatch_before_hook": "unknown"},
        },
        "rpc_io": {
            "rx": {"hook": "read", "dispatch_before_hook": "mux"},
            "tx": {"hook": "write", "dispatch_before_hook": "none"},
            "methods": [
                {"method": "status", "rx": "observed", "tx": "observed"},
                {"method": "metadata", "rx": "not_applicable", "tx": "not_exposed"},
            ],
        },
    });
    let context_row = |payload: Value| {
        row(
            "otel_cl_traffic_context",
            &event(json!({
                "event": {"name": "OTEL_CL_TRAFFIC_CONTEXT", "date_time": "2027-01-15T08:00:00Z"},
                "otel_cl_traffic_context": payload,
            })),
        )
    };
    assert_columns(
        &context_row(payload.clone()),
        &json!({
            "stream_io_rx_status": "observed",
            "stream_io_rx_hook": "read",
            "stream_io_rx_dispatch_before_hook": "mux",
            "stream_io_tx_status": "not_exposed",
            "stream_io_tx_hook": "unknown",
            "stream_io_tx_dispatch_before_hook": "unknown",
            "rpc_io_rx_hook": "read",
            "rpc_io_rx_dispatch_before_hook": "mux",
            "rpc_io_tx_hook": "write",
            "rpc_io_tx_dispatch_before_hook": "none",
            "rpc_io_method": ["status", "metadata"],
            "rpc_io_rx_status": ["observed", "not_applicable"],
            "rpc_io_tx_status": ["observed", "not_exposed"],
        }),
    );

    payload.as_object_mut().unwrap().remove("stream_io");
    payload.as_object_mut().unwrap().remove("rpc_io");
    assert_columns(
        &context_row(payload),
        &json!({
            "stream_io_rx_status": null,
            "stream_io_rx_hook": null,
            "stream_io_rx_dispatch_before_hook": null,
            "stream_io_tx_status": null,
            "stream_io_tx_hook": null,
            "stream_io_tx_dispatch_before_hook": null,
            "rpc_io_rx_hook": null,
            "rpc_io_rx_dispatch_before_hook": null,
            "rpc_io_tx_hook": null,
            "rpc_io_tx_dispatch_before_hook": null,
            "rpc_io_method": [],
            "rpc_io_rx_status": [],
            "rpc_io_tx_status": [],
        }),
    );
}

#[test]
fn sum_rows_store_exact_integer_values_alongside_float_values() {
    let point_row = |value: Value| {
        let mut point = json!({
            "metric": {
                "process_id": "p", "name": "eth.cl.p2p.stream.io",
                "start_time_unix_ns": "1800000000000000001",
                "time_unix_ns": "1800000000100000007"
            },
            "aggregation_temporality": "cumulative",
            "is_monotonic": true,
        });
        point
            .as_object_mut()
            .unwrap()
            .extend(value.as_object().unwrap().clone());
        row(
            "otel_metrics_sum",
            &event(json!({
                "event": {"name": "OTEL_METRICS_SUM", "date_time": "2027-01-15T08:00:00Z"},
                "otel_metrics_sum": point,
            })),
        )
    };
    for value in [0, (1 << 53) + 1, i64::MAX] {
        assert_columns(
            &point_row(json!({"as_int": value.to_string()})),
            &json!({"value_int": value}),
        );
    }
    assert_columns(
        &point_row(json!({"as_double": 1.25})),
        &json!({"value_int": null, "value": 1.25}),
    );
    assert_columns(&point_row(json!({})), &json!({"value_int": null}));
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
                    "randao_reveal_size": "1320",
                    "vrf_value": format!("0x{}", "dd".repeat(40)),
                    "randao_mix": format!("0x{}", "ee".repeat(32)),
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
            "eth1_data_block_hash": "\0".repeat(66),
            "builder_index": 5,
            "payload_present": true,
            "randao_reveal_size": 1320,
            "vrf_value": format!("0x{}", "dd".repeat(40)),
            "randao_mix": format!("0x{}", "ee".repeat(32)),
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
fn waggle_rows_keep_native_identity_readiness_and_exact_progress() {
    let mut env = envelope();
    env["schema_version"] = json!("eth.telemetry/0.6");
    env["record_digest"] = json!("source-test-digest");
    let root = format!("0x{}", "ab".repeat(32));
    let mut progress = vec![u32::MAX; 64];
    progress[5] = 0;
    let mut payload = json!({
        "envelope": env,
        "message": {"topic": "/example/waggle", "transport": "waggle", "slot": "0",
            "aggregator_index": "42", "woof_header_root": root},
        "tracking": {"process_id": "tracking-process", "id": "first-attempt"},
        "terminal": {"process_id": "tracking-process", "unix_ns": "1800000000123456789", "mono_ns": "3210"},
        "outcome": "expired",
        "reason": "timeout",
        "reconstruction_ready": {"missing": "not_reached"},
        "waggle_progress": {"format": "woof_all_64_v1", "piece_offsets_us": progress,
            "header_ready": {"missing": "not_exposed"},
            "first_valid_piece": {"time": {"process_id": "tracking-process", "unix_ns": "1800000000123456321", "mono_ns": "0"}}},
    });
    let receipt = |payload: &Value| {
        event(json!({
            "event": {"name": "OTEL_PQ_AGGREGATE_RECEIVE_INCOMPLETE", "date_time": "2027-01-15T08:00:00.123456789Z"},
            "meta": meta(),
            "otel_pq_aggregate_receive_incomplete": payload
        }))
    };
    assert_columns(
        &row("otel_pq_aggregate_receive_incomplete", &receipt(&payload)),
        &json!({
            "message_transport": "waggle",
            "message_slot": 0,
            "message_aggregator_index": 42,
            "message_gossip_message_id": null,
            "message_woof_header_root": root,
            "tracking_id": "first-attempt",
            "terminal_date_time": 1_800_000_000_123_456_789_i64,
            "terminal_mono_ns": 3210,
            "reconstruction_ready_date_time": null,
            "reconstruction_ready_missing": "not_reached",
            "waggle_progress_format": "woof_all_64_v1",
            "waggle_progress_header_ready_date_time": null,
            "waggle_progress_header_ready_missing": "not_exposed",
            "waggle_progress_first_valid_piece_date_time": 1_800_000_000_123_456_321_i64,
            "waggle_progress_first_valid_piece_mono_ns": 0,
            "waggle_progress_piece_offsets_us": progress,
            "record_digest": "source-test-digest",
        }),
    );

    payload
        .as_object_mut()
        .expect("payload")
        .remove("waggle_progress");
    assert_columns(
        &row("otel_pq_aggregate_receive_incomplete", &receipt(&payload)),
        &json!({
            "tracking_id": "first-attempt",
            "waggle_progress_format": null,
            "waggle_progress_piece_offsets_us": [],
            "reconstruction_ready_missing": "not_reached"
        }),
    );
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
                json!({"source_address": address, "validator_pubkey": pubkey, "pq_data": format!("0x{}", "dd".repeat(80)), "sweep_threshold": "2048"}),
            ),
        ),
        &json!({
            "slot": 65,
            "block_version": "heze",
            "block_number": 900,
            "position_in_block": 1,
            "source_address": address,
            "validator_pubkey": pubkey,
            "pq_data": format!("0x{}", "dd".repeat(80)),
            "sweep_threshold": 2048,
            "meta_network_name": "hegota",
        }),
    );
    assert_columns(
        &row(
            "canonical_beacon_block_execution_request_builder_pq_registration",
            &request(
                "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_PQ_REGISTRATION",
                json!({"source_address": address, "builder_pubkey": pubkey, "pq_data": format!("0x{}", "ee".repeat(36))}),
            ),
        ),
        &json!({
            "block_hash": format!("0x{}", "bb".repeat(32)),
            "builder_pubkey": pubkey,
            "pq_data": format!("0x{}", "ee".repeat(36)),
        }),
    );
}

#[test]
fn an_attesting_set_writes_its_summary_and_one_row_per_listed_member() {
    let attesting_set = event(json!({
        "event": {"name": "BEACON_API_ETH_V1_BEACON_STATE_ATTESTING_SET", "date_time": "2027-01-15T08:00:00Z"},
        "meta": {"client": {
            "name": "cannon-1",
            "ethereum": {"network": {"name": "orbnet"}},
            "BEACON_API_ETH_V1_BEACON_STATE_ATTESTING_SET": {
                "epoch": {"number": "12", "start_date_time": "2027-01-15T08:00:00Z"},
                "state_id": "384"
            }
        }},
        "BEACON_API_ETH_V1_BEACON_STATE_ATTESTING_SET": {
            "core_size": "2",
            "orbit_size": "1",
            "orbit_candidate_count": "5",
            "core_entry_balance": "64000000000",
            "core_effective_balance": "96000000000",
            "orbit_effective_balance": "32000000000",
            "core_entered": "1",
            "core_left": "1",
            "orbit_entered": "0",
            "orbit_left": "0",
            "core_reranked": false,
            "has_previous": true,
            "core_listed": true,
            "orbit_listed": false,
            "members": [
                {"validator_index": "7", "role": "core", "core_rank": "0", "effective_balance": "64000000000"},
                {"validator_index": "3", "role": "core", "core_rank": "1", "effective_balance": "32000000000"}
            ]
        }
    }));
    assert_columns(
        &row("canonical_beacon_state_attesting_set", &attesting_set),
        &json!({
            "epoch": 12,
            "state_id": "384",
            "core_size": 2,
            "orbit_size": 1,
            "orbit_candidate_count": 5,
            "core_entry_balance": 64_000_000_000u64,
            "core_entered": 1,
            "core_reranked": false,
            "core_listed": true,
            "orbit_listed": false,
            "meta_network_name": "orbnet",
        }),
    );
    let members = flatten("canonical_beacon_state_attesting_set_member", &attesting_set).unwrap();
    assert_eq!(members.len(), 2);
    assert_columns(
        &members[1],
        &json!({
            "epoch": 12,
            "role": "core",
            "validator_index": 3,
            "core_rank": 1,
            "effective_balance": 32_000_000_000u64,
        }),
    );
}

#[test]
fn pq_attestation_signatures_write_their_roles_and_block_summary() {
    let block = json!({
        "slot": {"number": "321", "start_date_time": "2027-01-15T09:04:12Z"},
        "epoch": {"number": "10", "start_date_time": "2027-01-15T09:04:00Z"},
        "version": "pq",
        "root": format!("0x{}", "aa".repeat(32))
    });
    let summary = event(json!({
        "event": {"name": "BEACON_API_ETH_V2_BEACON_BLOCK_PQ_ATTESTATION_SUMMARY", "date_time": "2027-01-15T09:05:00Z"},
        "meta": {"client": {
            "name": "cannon-1",
            "ethereum": {"network": {"name": "orbnet"}},
            "BEACON_API_ETH_V2_BEACON_BLOCK_PQ_ATTESTATION_SUMMARY": {"block": block}
        }},
        "BEACON_API_ETH_V2_BEACON_BLOCK_PQ_ATTESTATION_SUMMARY": {
            "attestation_count": "2",
            "signature_count": "3",
            "core_signature_count": "2",
            "orbit_signature_count": "1",
            "attester_slashing_signature_count": "0",
            "core_inclusion_delay_min": "1",
            "core_inclusion_delay_max": "4",
            "core_inclusion_delay_sum": "5",
            "orbit_inclusion_delay_sum": "0"
        }
    }));
    assert_columns(
        &row("canonical_beacon_block_pq_attestation_summary", &summary),
        &json!({
            "slot": 321,
            "epoch": 10,
            "block_version": "pq",
            "signature_count": 3,
            "core_signature_count": 2,
            "orbit_signature_count": 1,
            "core_inclusion_delay_min": 1,
            "core_inclusion_delay_max": 4,
            "core_inclusion_delay_sum": 5,
            "orbit_inclusion_delay_min": null,
            "orbit_inclusion_delay_sum": 0,
        }),
    );

    let checkpoint = |epoch: &str| json!({"epoch": epoch, "root": format!("0x{}", "bb".repeat(32))});
    let epoch =
        |number: &str| json!({"epoch": {"number": number, "start_date_time": "2027-01-15T09:04:00Z"}});
    let elaborated = event(json!({
        "event": {"name": "BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION", "date_time": "2027-01-15T09:05:00Z"},
        "meta": {"client": {
            "name": "cannon-1",
            "ethereum": {"network": {"name": "orbnet"}},
            "BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION": {
                "block": block,
                "position_in_block": "0",
                "slot": {"number": "320", "start_date_time": "2027-01-15T09:04:06Z"},
                "epoch": {"number": "10", "start_date_time": "2027-01-15T09:04:00Z"},
                "source": epoch("9"),
                "target": epoch("10")
            }
        }},
        "BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION": {
            "data": {
                "slot": "320",
                "index": "0",
                "beacon_block_root": format!("0x{}", "cc".repeat(32)),
                "source": checkpoint("9"),
                "target": checkpoint("10")
            },
            "validator_indexes": ["90", "6"],
            "validator_roles": ["core", "orbit"],
            "signature_count": "3",
            "committee_bits": "0x0100000000000000"
        }
    }));
    assert_columns(
        &row("canonical_beacon_elaborated_attestation", &elaborated),
        &json!({
            "validators": [90, 6],
            "validator_roles": ["core", "orbit"],
            "attestation_signature_count": 3,
            "attestation_committee_bits": "0x0100000000000000",
        }),
    );
}

#[test]
fn a_preregistration_change_writes_one_row() {
    let change = event(json!({
        "event": {"name": "BEACON_API_ETH_V1_BEACON_STATE_PREREGISTRATION", "date_time": "2027-01-15T09:05:00Z"},
        "meta": {"client": {
            "name": "cannon-1",
            "ethereum": {"network": {"name": "orbnet"}},
            "BEACON_API_ETH_V1_BEACON_STATE_PREREGISTRATION": {
                "epoch": {"number": "12", "start_date_time": "2027-01-15T09:04:00Z"},
                "state_id": "384",
                "previous_state_id": "352"
            }
        }},
        "BEACON_API_ETH_V1_BEACON_STATE_PREREGISTRATION": {
            "kind": "builder",
            "change": "consumed",
            "pubkey": format!("0x{}", "ab".repeat(40)),
            "withdrawal_credentials": format!("0x{}", "03".repeat(32)),
            "expiry_epoch": "8204",
            "position": "2"
        }
    }));
    assert_columns(
        &row("canonical_beacon_state_preregistration", &change),
        &json!({
            "epoch": 12,
            "previous_state_id": "352",
            "kind": "builder",
            "change": "consumed",
            "position": 2,
            "pubkey": format!("0x{}", "ab".repeat(40)),
            "vrf_root": null,
            "expiry_epoch": 8204,
        }),
    );
}

#[test]
fn pq_execution_requests_write_their_tables() {
    let request = |name: &str, payload: Value| {
        event(json!({
            "event": {"name": name, "date_time": "2027-01-15T08:00:00Z"},
            "meta": {"client": {
                "name": "cannon-1",
                "ethereum": {"network": {"name": "orbnet"}},
                name: {
                    "block": {
                        "slot": {"number": "65", "start_date_time": "2027-01-15T08:00:12Z"},
                        "epoch": {"number": "2", "start_date_time": "2027-01-15T08:00:00Z"},
                        "version": "pq",
                        "root": format!("0x{}", "aa".repeat(32))
                    },
                    "position_in_block": "3",
                    "block_number": "900",
                    "block_hash": format!("0x{}", "bb".repeat(32))
                }
            }},
            name: payload
        }))
    };
    let pubkey = format!("0x{}", "cc".repeat(40));
    let credentials = format!("0x{}", "01".repeat(32));
    assert_columns(
        &row(
            "canonical_beacon_block_execution_request_voluntary_exit",
            &request(
                "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_VOLUNTARY_EXIT",
                json!({"pubkey": pubkey}),
            ),
        ),
        &json!({"slot": 65, "block_version": "pq", "block_number": 900, "position_in_block": 3, "pubkey": pubkey}),
    );
    assert_columns(
        &row(
            "canonical_beacon_block_execution_request_validator_preregistration",
            &request(
                "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_VALIDATOR_PREREGISTRATION",
                json!({"pubkey": pubkey, "withdrawal_credentials": credentials, "vrf_root": format!("0x{}", "dd".repeat(40))}),
            ),
        ),
        &json!({"pubkey": pubkey, "withdrawal_credentials": credentials, "vrf_root": format!("0x{}", "dd".repeat(40))}),
    );
    assert_columns(
        &row(
            "canonical_beacon_block_execution_request_builder_preregistration",
            &request(
                "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_PREREGISTRATION",
                json!({"pubkey": pubkey, "withdrawal_credentials": credentials}),
            ),
        ),
        &json!({"block_hash": format!("0x{}", "bb".repeat(32)), "pubkey": pubkey, "withdrawal_credentials": credentials}),
    );
}

#[test]
fn validator_pq_keys_write_one_row_per_listed_validator() {
    let keys = event(json!({
        "event": {"name": "BEACON_API_ETH_V1_BEACON_STATE_VALIDATOR_PQ_KEY", "date_time": "2027-01-15T09:05:00Z"},
        "meta": {"client": {
            "name": "cannon-1",
            "ethereum": {"network": {"name": "orbnet"}},
            "BEACON_API_ETH_V1_BEACON_STATE_VALIDATOR_PQ_KEY": {
                "epoch": {"number": "0", "start_date_time": "2027-01-15T09:04:00Z"},
                "state_id": "0"
            }
        }},
        "BEACON_API_ETH_V1_BEACON_STATE_VALIDATOR_PQ_KEY": {"validators": [
            {"index": "0", "xmss_pubkey": format!("0x{}", "aa".repeat(40)), "vrf_root": format!("0x{}", "bb".repeat(40))},
            {"index": "7", "xmss_pubkey": format!("0x{}", "cc".repeat(40)), "vrf_root": format!("0x{}", "dd".repeat(40)), "execution_address": format!("0x{}", "11".repeat(20)), "max_effective_balance": "8192000000000"}
        ]}
    }));
    let rows = flatten("canonical_beacon_validators_pq_keys", &keys).unwrap();
    assert_eq!(rows.len(), 2);
    assert_columns(
        &rows[1],
        &json!({
            "epoch": 0,
            "index": 7,
            "xmss_pubkey": format!("0x{}", "cc".repeat(40)),
            "vrf_root": format!("0x{}", "dd".repeat(40)),
            "execution_address": format!("0x{}", "11".repeat(20)),
            "max_effective_balance": 8_192_000_000_000_u64,
        }),
    );
}

#[test]
fn heze_pq_registration_changes_write_one_row_each() {
    let changes = event(json!({
        "event": {"name": "BEACON_API_ETH_V1_BEACON_STATE_PQ_REGISTRATION", "date_time": "2027-01-15T09:05:00Z"},
        "meta": {"client": {
            "name": "cannon-1",
            "ethereum": {"network": {"name": "hegota"}},
            "BEACON_API_ETH_V1_BEACON_STATE_PQ_REGISTRATION": {
                "epoch": {"number": "226", "start_date_time": "2027-01-15T09:04:00Z"},
                "state_id": "7232"
            }
        }},
        "BEACON_API_ETH_V1_BEACON_STATE_PQ_REGISTRATION": {"changes": [
            {"kind": "validator", "change": "updated", "position": "0", "validator_index": "0", "pq_data": "0xaa", "target_index": "3", "sweep_threshold": "2048", "registration_slot": "7201"},
            {"kind": "builder", "change": "added", "position": "1", "builder_pubkey": "0xbb", "pq_data": "0xcc", "registration_slot": "7202"}
        ]}
    }));
    let rows = flatten("canonical_beacon_state_pq_registration", &changes).unwrap();
    assert_eq!(rows.len(), 2);
    assert_columns(
        &rows[0],
        &json!({
            "epoch": 226,
            "state_id": "7232",
            "kind": "validator",
            "change": "updated",
            "position": 0,
            "validator_index": 0,
            "builder_pubkey": null,
            "target_index": 3,
            "sweep_threshold": 2048,
            "registration_slot": 7201,
        }),
    );
    assert_columns(
        &rows[1],
        &json!({
            "kind": "builder",
            "position": 1,
            "validator_index": null,
            "builder_pubkey": "0xbb",
            "target_index": null,
            "sweep_threshold": null,
        }),
    );
}
