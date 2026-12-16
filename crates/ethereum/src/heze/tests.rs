use std::path::PathBuf;

use serde_json::Value;
use ssz::{Decode, Encode};
use tree_hash::TreeHash;
use types::{ChainSpec, Epoch, ForkName, MainnetEthSpec};
use xatu_proto::xatu::eth::v2::{BlockVersion, event_block_v2::Message};

use crate::{
    beacon_block::{SignedBlock, SignedEnvelope, event_block_v2},
    heze,
};

type E = MainnetEthSpec;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/heze")
        .join(name)
}

struct Fixture {
    ssz: Vec<u8>,
    root: String,
    value: Value,
}

fn fixture(name: &str) -> Fixture {
    let compressed = std::fs::read(path(&format!("{name}.ssz_snappy"))).unwrap();
    let ssz = snap::raw::Decoder::new().decompress_vec(&compressed).unwrap();
    let meta: Value = serde_json::from_slice(&std::fs::read(path(&format!("{name}.json"))).unwrap()).unwrap();
    assert_eq!(meta["ssz_len"].as_u64().unwrap() as usize, ssz.len());
    Fixture {
        ssz,
        root: meta["root"].as_str().unwrap().to_string(),
        value: meta["value"].clone(),
    }
}

fn api_data<T: serde::de::DeserializeOwned>(name: &str) -> T {
    let doc: Value =
        serde_json::from_slice(&std::fs::read(path(&format!("{name}.api.json"))).unwrap()).unwrap();
    assert_eq!(doc["version"], "heze");
    serde_json::from_value(doc["data"].clone()).unwrap()
}

fn root_hex<T: TreeHash>(v: &T) -> String {
    format!("{:#x}", v.tree_hash_root())
}

fn check_roundtrip<T: Decode + Encode + TreeHash>(name: &str) -> (T, Fixture) {
    let f = fixture(name);
    let decoded = T::from_ssz_bytes(&f.ssz).unwrap();
    assert_eq!(
        decoded.as_ssz_bytes(),
        f.ssz,
        "{name} re-encodes to the spec's bytes"
    );
    assert_eq!(root_hex(&decoded), f.root, "{name} hashes to the spec's root");
    (decoded, f)
}

fn str_at<'a>(v: &'a Value, pointer: &str) -> &'a str {
    v.pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("{pointer}"))
}

fn u64_at(v: &Value, pointer: &str) -> u64 {
    v.pointer(pointer)
        .and_then(Value::as_u64)
        .unwrap_or_else(|| panic!("{pointer}"))
}

#[test]
fn spec_containers_decode_reencode_and_hash_like_the_spec() {
    check_roundtrip::<heze::ExecutionRequests<E>>("execution_requests");
    check_roundtrip::<heze::BeaconBlockBody<E>>("beacon_block_body");
    check_roundtrip::<heze::SignedBeaconBlock<E>>("signed_beacon_block");
    check_roundtrip::<heze::SignedExecutionPayloadEnvelope<E>>("signed_execution_payload_envelope");
}

#[test]
fn beacon_state_decodes_and_hashes_like_the_spec() {
    let (state, f) = check_roundtrip::<heze::BeaconState<E>>("beacon_state");
    let v = &f.value;
    assert_eq!(state.slot.as_u64(), u64_at(v, "/slot"));
    assert_eq!(
        state.latest_block_header.slot.as_u64(),
        u64_at(v, "/latest_block_header/slot")
    );
    assert_eq!(
        state.finalized_checkpoint.epoch.as_u64(),
        u64_at(v, "/finalized_checkpoint/epoch")
    );
    assert_eq!(state.builders.len(), v["builders"].as_array().unwrap().len());
    assert_eq!(state.ptc_window.len(), u64_at(v, "/ptc_window_len") as usize);
    assert_eq!(
        state.ptc_window.get(1).unwrap().to_vec(),
        v["ptc_window"][1]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i.as_u64().unwrap())
            .collect::<Vec<_>>()
    );
    let pq = state.validator_pq_registrations.get(0).unwrap();
    assert_eq!(
        pq.validator_index,
        u64_at(v, "/validator_pq_registrations/0/validator_index")
    );
    assert_eq!(
        xatu_common::bytes::hex0x(&pq.pq_data),
        str_at(v, "/validator_pq_registrations/0/pq_data")
    );
}

#[test]
fn beacon_api_json_matches_the_ssz() {
    let (block, _) = check_roundtrip::<heze::SignedBeaconBlock<E>>("signed_beacon_block");
    assert_eq!(
        api_data::<heze::SignedBeaconBlock<E>>("signed_beacon_block"),
        block
    );
    let (envelope, _) =
        check_roundtrip::<heze::SignedExecutionPayloadEnvelope<E>>("signed_execution_payload_envelope");
    assert_eq!(
        api_data::<heze::SignedExecutionPayloadEnvelope<E>>("signed_execution_payload_envelope"),
        envelope
    );
}

#[test]
fn blocks_at_heze_slots_decode_as_heze() {
    let f = fixture("signed_beacon_block");
    let mut spec = ForkName::Gloas.make_genesis_spec(ChainSpec::mainnet());
    spec.heze_fork_epoch = Some(Epoch::new(0));
    let block = SignedBlock::<E>::from_ssz_bytes(&f.ssz, &spec).unwrap();
    assert_eq!(block.fork_name_unchecked(), ForkName::Heze);
    assert_eq!(block.slot().as_u64(), u64_at(&f.value, "/message/slot"));
    assert_eq!(
        block,
        SignedBlock::from_ssz_bytes_by_fork(&f.ssz, ForkName::Heze).unwrap()
    );

    spec.heze_fork_epoch = None;
    assert!(SignedBlock::<E>::from_ssz_bytes(&f.ssz, &spec).is_err());
}

#[test]
fn heze_block_event_carries_the_gloas_message_without_eth1_data_and_deposits() {
    let f = fixture("signed_beacon_block");
    let block = SignedBlock::<E>::from_ssz_bytes_by_fork(&f.ssz, ForkName::Heze).unwrap();
    let event = event_block_v2(&block).unwrap();
    let v = &f.value["message"];
    assert_eq!(event.version, BlockVersion::Heze as i32);
    assert_eq!(event.signature, str_at(&f.value, "/signature"));
    let Some(Message::GloasBlock(m)) = event.message else {
        panic!("heze blocks use the gloas message");
    };
    assert_eq!(m.slot.unwrap().value, u64_at(v, "/slot"));
    assert_eq!(m.proposer_index.unwrap().value, u64_at(v, "/proposer_index"));
    assert_eq!(m.parent_root, str_at(v, "/parent_root"));
    assert_eq!(m.state_root, str_at(v, "/state_root"));
    let body = m.body.unwrap();
    assert_eq!(body.eth1_data, None);
    assert_eq!(body.deposits.len(), 0);
    assert_eq!(body.randao_reveal, str_at(v, "/body/randao_reveal"));
    assert_eq!(body.graffiti, str_at(v, "/body/graffiti"));
    assert_eq!(
        body.attestations.len(),
        v["body"]["attestations"].as_array().unwrap().len()
    );
    assert_eq!(
        body.attestations[1].data.as_ref().unwrap().beacon_block_root,
        str_at(v, "/body/attestations/1/data/beacon_block_root")
    );
    assert_eq!(
        body.voluntary_exits.len(),
        v["body"]["voluntary_exits"].as_array().unwrap().len()
    );
    assert_eq!(
        body.sync_aggregate.unwrap().sync_committee_bits,
        str_at(v, "/body/sync_aggregate/sync_committee_bits")
    );
    assert_eq!(
        body.payload_attestations[1]
            .data
            .as_ref()
            .unwrap()
            .beacon_block_root,
        str_at(v, "/body/payload_attestations/1/data/beacon_block_root")
    );
    let bid = body.signed_execution_payload_bid.unwrap().message.unwrap();
    assert_eq!(
        bid.block_hash,
        str_at(v, "/body/signed_execution_payload_bid/message/block_hash")
    );
    assert_eq!(
        bid.builder_index.unwrap().value,
        u64_at(v, "/body/signed_execution_payload_bid/message/builder_index")
    );

    let requests = body.parent_execution_requests.unwrap();
    let expected = &v["body"]["parent_execution_requests"];
    for (field, got) in [
        ("deposits", requests.deposits.len()),
        ("withdrawals", requests.withdrawals.len()),
        ("consolidations", requests.consolidations.len()),
        ("builder_deposits", requests.builder_deposits.len()),
        ("builder_exits", requests.builder_exits.len()),
        (
            "validator_pq_registrations",
            requests.validator_pq_registrations.len(),
        ),
        (
            "builder_pq_registrations",
            requests.builder_pq_registrations.len(),
        ),
    ] {
        assert_eq!(got, expected[field].as_array().unwrap().len(), "{field}");
    }
    assert_ne!(requests.validator_pq_registrations.len(), 0);
    assert_ne!(requests.builder_pq_registrations.len(), 0);
    for (i, r) in requests.validator_pq_registrations.iter().enumerate() {
        let want = &expected["validator_pq_registrations"][i];
        assert_eq!(
            r.source_address.as_ref().unwrap().value.to_lowercase(),
            want["source_address"]
        );
        assert_eq!(
            r.validator_pubkey.as_ref().unwrap().value,
            want["validator_pubkey"]
        );
        assert_eq!(r.pq_data.as_ref().unwrap().value, want["pq_data"]);
    }
    for (i, r) in requests.builder_pq_registrations.iter().enumerate() {
        let want = &expected["builder_pq_registrations"][i];
        assert_eq!(
            r.source_address.as_ref().unwrap().value.to_lowercase(),
            want["source_address"]
        );
        assert_eq!(r.builder_pubkey.as_ref().unwrap().value, want["builder_pubkey"]);
        assert_eq!(r.pq_data.as_ref().unwrap().value, want["pq_data"]);
    }
}

#[test]
fn heze_envelopes_expose_their_pq_registration_requests() {
    let f = fixture("signed_execution_payload_envelope");
    let envelope = SignedEnvelope::<E>::from_ssz_bytes_by_fork(&f.ssz, ForkName::Heze).unwrap();
    let v = &f.value["message"];
    assert_eq!(
        format!("{:#x}", envelope.beacon_block_root()),
        str_at(v, "/beacon_block_root")
    );
    assert_eq!(
        format!("{:#x}", envelope.payload().block_hash.into_root()),
        str_at(v, "/payload/block_hash")
    );
    let requests = &v["execution_requests"];
    assert_eq!(
        envelope.execution_requests().validator_pq_registrations.len(),
        requests["validator_pq_registrations"].as_array().unwrap().len()
    );
    assert_eq!(
        envelope.execution_requests().builder_pq_registrations[0]
            .pq_data
            .as_ref()
            .unwrap()
            .value,
        str_at(requests, "/builder_pq_registrations/0/pq_data")
    );
    assert_eq!(
        envelope.execution_requests().builder_deposits.len(),
        requests["builder_deposits"].as_array().unwrap().len()
    );
    assert!(SignedEnvelope::<E>::from_ssz_bytes_by_fork(&f.ssz, ForkName::Gloas).is_err());
}

#[test]
fn lodestar_heze_block_and_envelope_decode_from_ssz_and_json_at_the_node_root() {
    let file = |name: &str| std::fs::read(path(&format!("lodestar/{name}"))).unwrap();
    let root = String::from_utf8(file("block_root.txt")).unwrap();

    let block = heze::SignedBeaconBlock::<E>::from_ssz_bytes(&file("signed_beacon_block.ssz")).unwrap();
    assert_eq!(
        api_data::<heze::SignedBeaconBlock<E>>("lodestar/signed_beacon_block"),
        block
    );
    assert_eq!(block.as_ssz_bytes(), file("signed_beacon_block.ssz"));
    assert_eq!(root_hex(&block.message), root);
    let event = event_block_v2(&SignedBlock::Heze(block)).unwrap();
    assert_eq!(event.version, BlockVersion::Heze as i32);

    let envelope = heze::SignedExecutionPayloadEnvelope::<E>::from_ssz_bytes(&file(
        "signed_execution_payload_envelope.ssz",
    ))
    .unwrap();
    assert_eq!(
        api_data::<heze::SignedExecutionPayloadEnvelope<E>>("lodestar/signed_execution_payload_envelope"),
        envelope
    );
    assert_eq!(format!("{:#x}", envelope.message.beacon_block_root), root);
}
