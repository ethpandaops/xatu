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
