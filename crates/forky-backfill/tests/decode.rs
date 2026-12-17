use std::io::Write as _;

use flate2::{Compression, write::GzEncoder};
use xatu_forky_backfill::frame::{Chain, IMPLEMENTATION, decode};
use xatu_proto::xatu::{client_meta::AdditionalData, decorated_event::Data, event::Name};

#[cfg(test)]
fn gzip(json: &serde_json::Value) -> Vec<u8> {
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(json.to_string().as_bytes()).unwrap();
    gz.finish().unwrap()
}

fn root(b: u8) -> String {
    format!("0x{}", format!("{b:02x}").repeat(32))
}

fn frame(metadata: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "data": {
            "justified_checkpoint": {"epoch": "194511", "root": root(2)},
            "finalized_checkpoint": {"epoch": "194510", "root": root(1)},
            "fork_choice_nodes": [
                {"slot": "6224320", "block_root": root(1), "parent_root": format!("0x{}", "00".repeat(32)),
                 "justified_epoch": "194509", "finalized_epoch": "194508", "weight": "100", "validity": "VALID",
                 "execution_block_hash": root(0xe1)},
                {"slot": 6_224_352, "block_root": root(2), "parent_root": root(1),
                 "weight": 90, "validity": "valid", "execution_block_hash": root(0xe2)}
            ]
        },
        "metadata": metadata
    })
}

#[test]
fn frames_from_2023_with_numeric_wall_clock_fields_decode() {
    let raw = gzip(&frame(&serde_json::json!({
        "id": "6243f8c3-b36b-49be-9987-80b643620dc1",
        "node": "xatu-sentry-sfo3-mainnet-lighthouse-001",
        "fetched_at": "2023-04-15T00:00:03.250000001Z",
        "wall_clock_slot": 6_224_398,
        "wall_clock_epoch": 194_512,
        "labels": [
            "xatu_event_name=BEACON_API_ETH_V1_DEBUG_FORK_CHOICE",
            "consensus_client_implementation=lighthouse",
            "consensus_client_version=Lighthouse/v4.0.1-a3669ab+/x86_64-linux"
        ],
        "consensus_client": "lighthouse",
        "event_source": "xatu_polling"
    })));

    let converted = decode(&raw, &Chain::by_name("mainnet").unwrap()).unwrap();
    let event = converted.event.unwrap();

    assert_eq!(
        event.event.as_ref().unwrap().name,
        Name::BeaconApiEthV1DebugForkChoiceV2 as i32
    );
    let client = event.meta.unwrap().client.unwrap();
    assert_eq!(client.name, "xatu-sentry-sfo3-mainnet-lighthouse-001");
    assert_eq!(client.implementation, IMPLEMENTATION);
    let ethereum = client.ethereum.unwrap();
    assert_eq!(ethereum.network.unwrap().name, "mainnet");
    let consensus = ethereum.consensus.unwrap();
    assert_eq!(consensus.implementation, "lighthouse");
    assert_eq!(consensus.version, "Lighthouse/v4.0.1-a3669ab+/x86_64-linux");
    let Some(AdditionalData::EthV1DebugForkChoiceV2(a)) = client.additional_data else {
        panic!("additional data");
    };
    let snapshot = a.snapshot.unwrap();
    let slot = snapshot.request_slot.unwrap();
    assert_eq!(slot.number.unwrap().value, 6_224_398);
    assert_eq!(slot.start_date_time.unwrap().seconds, 1_681_516_799);
    assert_eq!(
        snapshot.request_epoch.unwrap().start_date_time.unwrap().seconds,
        1_681_516_631
    );
    assert_eq!(snapshot.requested_at_slot_start_diff_ms.unwrap().value, 4250);
    assert_eq!(snapshot.request_duration_ms, None);
    let ts = snapshot.timestamp.unwrap();
    assert_eq!((ts.seconds, ts.nanos), (1_681_516_803, 250_000_001));
    let Some(Data::EthV1ForkChoiceV2(fc)) = event.data else {
        panic!("data");
    };
    assert_eq!(fc.justified_checkpoint.unwrap().epoch.unwrap().value, 194_511);
    let nodes = fc.fork_choice_nodes;
    assert_eq!(nodes[0].validity, "valid");
    assert_eq!(nodes[1].slot.unwrap().value, 6_224_352);
    assert_eq!(nodes[1].weight.unwrap().value, 90);
    assert_eq!(nodes[1].justified_epoch, None);
}

#[test]
fn reorg_frames_keep_the_dump_after_the_reorg_and_the_reorg_event() {
    let chain = Chain::by_name("mainnet").unwrap();
    let reorg_frame = |timing: &str| {
        gzip(&frame(&serde_json::json!({
            "id": "1b0e0580-839d-41b9-b3e0-8262da3161ef",
            "node": "ethpandaops/mainnet/utility-mainnet-teku-erigon-001",
            "fetched_at": "2026-12-16T00:02:36Z",
            "wall_clock_slot": "15879611",
            "wall_clock_epoch": "496237",
            "labels": [
                "xatu_reorg_event_slot=15879611",
                "xatu_reorg_event_depth=2",
                format!("xatu_reorg_event_old_head_block={}", root(0xf9)),
                format!("xatu_reorg_event_new_head_block={}", root(0xaf)),
                format!("xatu_reorg_frame_timing={timing}")
            ],
            "consensus_client": "teku",
            "event_source": "xatu_reorg_event"
        })))
    };

    assert!(decode(&reorg_frame("before"), &chain).unwrap().event.is_none());
    let event = decode(&reorg_frame("after"), &chain).unwrap().event.unwrap();

    assert_eq!(
        event.event.as_ref().unwrap().name,
        Name::BeaconApiEthV1DebugForkChoiceReorgV2 as i32
    );
    let Some(Data::EthV1ForkChoiceReorgV2(r)) = event.data else {
        panic!("data");
    };
    assert!(r.before.is_none() && r.after.is_some());
    let reorg = r.event.unwrap();
    assert_eq!(reorg.slot.unwrap().value, 15_879_611);
    assert_eq!(reorg.depth.unwrap().value, 2);
    assert_eq!(reorg.old_head_block, root(0xf9));
    assert_eq!(reorg.new_head_block, root(0xaf));
}

#[test]
fn frames_from_before_forky_stored_the_client_take_it_from_the_labels() {
    let chain = Chain::by_name("mainnet").unwrap();
    let april_2023 = |labels: serde_json::Value| {
        gzip(&frame(&serde_json::json!({
            "id": "6243f8c3-b36b-49be-9987-80b643620dc1",
            "node": "xatu-sentry-ams3-mainnet-prysm-001",
            "fetched_at": "2023-04-15T00:00:03Z",
            "wall_clock_slot": 6_224_398,
            "wall_clock_epoch": 194_512,
            "labels": labels
        })))
    };

    for labels in [
        serde_json::json!([
            "xatu_event_name_v2=BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG",
            "xatu_event_name=BEACON_API_ETH_V1_DEBUG_FORK_CHOICE",
            "consensus_client_implementation_version=v1",
            "consensus_client_implementation=prysm",
            "fetch_request_duration_ms=812"
        ]),
        serde_json::json!([
            "xatu_event_nameBEACON_API_ETH_V1_DEBUG_FORK_CHOICE",
            "consensus_client_implementationprysm",
            "fetch_request_duration_ms812"
        ]),
    ] {
        let event = decode(&april_2023(labels.clone()), &chain)
            .unwrap()
            .event
            .unwrap();

        assert_eq!(
            event.event.as_ref().unwrap().name,
            Name::BeaconApiEthV1DebugForkChoiceV2 as i32,
            "{labels}"
        );
        let client = event.meta.unwrap().client.unwrap();
        assert_eq!(
            client.ethereum.unwrap().consensus.unwrap().implementation,
            "prysm",
            "{labels}"
        );
        let Some(AdditionalData::EthV1DebugForkChoiceV2(a)) = client.additional_data else {
            panic!("additional data");
        };
        assert_eq!(
            a.snapshot.unwrap().request_duration_ms.unwrap().value,
            812,
            "{labels}"
        );
    }

    for name in [
        "xatu_event_name=BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG",
        "xatu_event_nameBEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG",
    ] {
        let skipped = decode(&april_2023(serde_json::json!([name])), &chain).unwrap();
        assert!(skipped.event.is_none(), "{name}");
    }
}
