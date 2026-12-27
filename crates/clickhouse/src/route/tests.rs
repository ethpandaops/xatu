use base64::Engine as _;
use serde_json::{Value, json};
use xatu_proto::xatu::DecoratedEvent;

use crate::route::convert::decode_hex;
use crate::route::generated::libp2p_gossipsub_message_payload::Batch;
use crate::route::{ColumnarBatch as _, FlattenError, all, snapshot::Row};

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
fn a_prepared_gloas_block_carries_the_payload_built_for_it() {
    let block = |payload: Value| {
        let mut additional = json!({
            "epoch": {"number": "145154", "start_date_time": "2026-12-22T15:15:36Z"},
            "slot": {"number": "4644950", "start_date_time": "2026-12-22T15:20:00Z"},
            "version": "gloas",
            "total_bytes": "6753",
            "execution_value": "20471782550462485",
            "consensus_value": "47138046000000000"
        });
        additional
            .as_object_mut()
            .unwrap()
            .extend(payload.as_object().unwrap().clone());
        event(json!({
            "event": {"name": "BEACON_API_ETH_V3_VALIDATOR_BLOCK", "date_time": "2026-12-22T15:20:00Z"},
            "meta": {"client": {
                "name": "sentry-1",
                "ethereum": {"network": {"name": "hoodi"}},
                "eth_v3_validator_block": additional
            }},
            "eth_v3_validator_block": {"version": "GLOAS", "gloas_block": {
                "slot": "4644950",
                "state_root": "0x02",
                "body": {"signed_execution_payload_bid": {"message": {"block_hash": "0x05", "gas_limit": "1"}}}
            }}
        }))
    };
    assert_columns(
        &row(
            "beacon_api_eth_v3_validator_block",
            &block(json!({
                "transactions_count": "54",
                "execution_payload": {
                    "block_number": "4265200",
                    "gas_limit": "300000000",
                    "gas_used": "21000",
                    "base_fee_per_gas": "7",
                    "blob_gas_used": "131072",
                    "excess_blob_gas": "9"
                }
            })),
        ),
        &json!({
            "block_version": "gloas",
            "execution_payload_block_number": 4_265_200,
            "execution_payload_gas_limit": 300_000_000,
            "execution_payload_gas_used": 21000,
            "execution_payload_base_fee_per_gas": "7",
            "execution_payload_blob_gas_used": 131_072,
            "execution_payload_excess_blob_gas": 9,
            "execution_payload_transactions_count": 54,
        }),
    );
    assert_columns(
        &row("beacon_api_eth_v3_validator_block", &block(json!({}))),
        &json!({
            "execution_payload_block_number": 0,
            "execution_payload_gas_limit": null,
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

struct Vote {
    network: &'static str,
    topic: &'static str,
    message_id: &'static str,
    committee: u64,
    validator: u64,
    slot: u64,
    block_root: &'static str,
    source: (u64, &'static str),
    target: (u64, &'static str),
    signature: &'static str,
    wire: &'static str,
}

const MAINNET_VOTE: Vote = Vote {
    network: "mainnet",
    topic: "/eth2/8c9f62fe/beacon_attestation_1/ssz_snappy",
    message_id: "10b3e52c479745d9d8c17ccc69f0a06899455839",
    committee: 1,
    validator: 2_106_231,
    slot: 15_959_699,
    block_root: "0x2e9f59026a3c0274995cfd44c65ea3e3438dae8514ceb74c6348f5c7cf1c3d20",
    source: (
        498_739,
        "0xd43fe0a87927565c2b75faa97f8f818420867531224af75641419cbecbc97a39",
    ),
    target: (
        498_740,
        "0xf69782bb801c1aedbef05e6e4b41f29b4ed64c7131d91f17dd852573133f88dd",
    ),
    signature: "0x95c7fc0f2f3c92d3ec0538170350c1468cf2eda3924bdccfdf464744e1d526f3377536c398f84495948dc809b5285f2717907db564de734ea3087b9bf393afa55b0d7513118e7396a31c2a907168889331c54f831234d969fbcf5c4c5a3a525c",
    wire: "f0010401000901087723200509089386f305081101882e9f59026a3c0274995cfd44c65ea3e3438dae8514ceb74c6348f5c7cf1c3d20339c07052b80d43fe0a87927565c2b75faa97f8f818420867531224af75641419cbecbc97a39340d28f07ff69782bb801c1aedbef05e6e4b41f29b4ed64c7131d91f17dd852573133f88dd95c7fc0f2f3c92d3ec0538170350c1468cf2eda3924bdccfdf464744e1d526f3377536c398f84495948dc809b5285f2717907db564de734ea3087b9bf393afa55b0d7513118e7396a31c2a907168889331c54f831234d969fbcf5c4c5a3a525c",
};

const GLOAS_VOTE_WITH_PAYLOAD_PRESENT: Vote = Vote {
    network: "hoodi",
    topic: "/eth2/5ad30129/beacon_attestation_51/ssz_snappy",
    message_id: "54f2f3d9668be691b79eae8be89c67e47fd8b331",
    committee: 51,
    validator: 1_596_248,
    slot: 4_677_256,
    block_root: "0x56e83303fdd8599dbb6fe22df733a764e1fcf3900bf462153b0a9db348bf269c",
    source: (
        146_163,
        "0x1222cca4386a001e40c6f22590511bdbfe0a11028ff2113daaf576bb6f33267b",
    ),
    target: (
        146_164,
        "0x56e83303fdd8599dbb6fe22df733a764e1fcf3900bf462153b0a9db348bf269c",
    ),
    signature: "0xb064b96882217837b53cea2ff79433bc0a5375a237a52260227602ecc51d9060773da1fa3edccf32fe4d4d0b31670b000c303cae5b9035455c8c603b850a75383bb67edb367916f1b5c0ed0b47f18a083f003eff765dc56ab42954a7a461eba4",
    wire: "f001043300090108585b18050908885e4705080001050690000056e83303fdd8599dbb6fe22df733a764e1fcf3900bf462153b0a9db348bf269cf33a02052a801222cca4386a001e40c6f22590511bdbfe0a11028ff2113daaf576bb6f33267bf40d287e5000f05fb064b96882217837b53cea2ff79433bc0a5375a237a52260227602ecc51d9060773da1fa3edccf32fe4d4d0b31670b000c303cae5b9035455c8c603b850a75383bb67edb367916f1b5c0ed0b47f18a083f003eff765dc56ab42954a7a461eba4",
};

impl Vote {
    fn gossip_event(
        &self,
        name: &str,
        client: &str,
        message_id: &str,
        validator: &Value,
        payload: &Value,
    ) -> DecoratedEvent {
        let key = name.to_lowercase();
        let mut additional = json!({
            "wallclock_epoch": {"number": self.target.0.to_string(), "start_date_time": "2026-12-27T02:59:36Z"},
            "wallclock_slot": {"number": self.slot.to_string(), "start_date_time": "2026-12-27T03:01:12Z"},
            "topic": self.topic,
            "message_id": message_id,
            "message_size": self.wire.len() / 2
        });
        if let (Some(a), Some(validator)) = (additional.as_object_mut(), validator.as_object()) {
            a.extend(validator.clone());
        }
        event(json!({
            "event": {"name": name, "date_time": "2026-12-27T03:01:15Z"},
            "meta": {"client": {
                "name": client,
                "ethereum": {"network": {"name": self.network}},
                key.clone(): additional
            }},
            key: payload
        }))
    }

    fn captured(&self) -> DecoratedEvent {
        let wire = decode_hex(self.wire).expect("hex");
        self.gossip_event(
            "LIBP2P_TRACE_GOSSIPSUB_MESSAGE_PAYLOAD",
            "tysm-1",
            self.message_id,
            &json!({}),
            &json!({"data": base64::engine::general_purpose::STANDARD.encode(wire)}),
        )
    }

    fn reported(&self, message_id: &str, signature: &str) -> DecoratedEvent {
        self.gossip_event(
            "LIBP2P_TRACE_GOSSIPSUB_BEACON_ATTESTATION",
            "sidecar-1",
            message_id,
            &json!({"attesting_validator": {
                "committee_index": self.committee.to_string(),
                "index": self.validator.to_string()
            }}),
            &json!({
                "aggregation_bits": "0x",
                "signature": signature,
                "data": {
                    "slot": self.slot.to_string(),
                    "beacon_block_root": self.block_root,
                    "source": {"epoch": self.source.0.to_string(), "root": self.source.1},
                    "target": {"epoch": self.target.0.to_string(), "root": self.target.1}
                }
            }),
        )
    }
}

#[test]
fn a_signed_vote_is_stored_as_the_message_it_was_gossiped_as() {
    for vote in [MAINNET_VOTE, GLOAS_VOTE_WITH_PAYLOAD_PRESENT] {
        let mut batch = Batch::default();
        batch.flatten_to(&vote.captured()).expect("captured message");
        batch
            .flatten_to(&vote.reported(vote.message_id, vote.signature))
            .expect("signed vote");

        let decompress = |i| {
            snap::raw::Decoder::new()
                .decompress_vec(batch.message_data.get(i))
                .expect("snappy")
        };
        assert_eq!(decompress(1), decompress(0), "{}", vote.network);

        let rows = batch.snapshot();
        for column in [
            "meta_network_name",
            "wallclock_slot_start_date_time",
            "topic_fork_digest_value",
            "topic_name",
            "message_id",
        ] {
            assert_eq!(rows[1][column], rows[0][column], "sorting key column {column}");
        }
        assert!(
            rows[1]["updated_date_time"].as_i64() < rows[1]["wallclock_slot_start_date_time"].as_i64(),
            "a message captured at any time in the slot replaces a rebuilt one"
        );
        assert_eq!(rows[1]["message_size"], json!(batch.message_data.get(1).len()));
    }
}

#[test]
fn only_a_vote_that_matches_its_message_id_is_stored() {
    let vote = MAINNET_VOTE;
    let route = all()
        .into_iter()
        .find(|r| r.table_name() == "libp2p_gossipsub_message_payload")
        .expect("route for table");
    assert!(
        !route.should_process(&vote.reported(vote.message_id, "")),
        "a vote without its signature"
    );

    for (message_id, signature) in [
        (
            vote.message_id.to_string(),
            vote.signature.replacen("0x95", "0x96", 1),
        ),
        (vote.message_id.to_uppercase(), vote.signature.to_string()),
        (format!("0x{}", vote.message_id), vote.signature.to_string()),
    ] {
        let mut batch = route.new_batch();
        let outcome = batch.flatten_to(&vote.reported(&message_id, &signature));
        assert!(
            outcome.as_ref().is_err_and(FlattenError::is_invalid),
            "{message_id}: {outcome:?}"
        );
        assert_eq!(batch.rows(), 0);
    }
}
