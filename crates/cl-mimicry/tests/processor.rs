use std::sync::{
    Arc,
    atomic::{AtomicI64, Ordering},
};

use xatu_cl_mimicry::{
    config::{EventConfig, ShardingConfig},
    duties::Duties,
    event::TraceEvent,
    metrics::Metrics,
    processor::{Processor, ProcessorParts},
    sharding::UnifiedSharder,
    wallclock::Wallclock,
};
use xatu_proto::xatu::{
    ClientMeta,
    client_meta::{AdditionalData, Ethereum, ethereum::Network},
    decorated_event::Data,
    event::Name,
};

const PEER: &str = "16Uiu2HAm7QJpRnfGoEeJwqdFaKeVLJm8GhKVYC6fiVBvJnpaXCnq";

fn processor(events: EventConfig, sharding: &str) -> anyhow::Result<Processor> {
    processor_with_drift(events, sharding, Arc::default())
}

fn processor_with_drift(
    events: EventConfig,
    sharding: &str,
    clock_drift: Arc<AtomicI64>,
) -> anyhow::Result<Processor> {
    let sharding: ShardingConfig = serde_yaml::from_str(sharding)?;
    Ok(Processor::new(ProcessorParts {
        duties: Arc::new(Duties::default()),
        metrics: Metrics::new(),
        client_meta: ClientMeta {
            name: "test".into(),
            ethereum: Some(Ethereum {
                network: Some(Network {
                    name: "mainnet".into(),
                    id: 1,
                }),
                ..Default::default()
            }),
            ..Default::default()
        },
        sharder: UnifiedSharder::new(&sharding, true)?,
        wallclock: Wallclock::new(1_606_824_023, 12, 32),
        clock_drift,
        events,
    }))
}

fn names(batches: &[Vec<xatu_proto::xatu::DecoratedEvent>]) -> Vec<i32> {
    batches
        .iter()
        .flatten()
        .filter_map(|e| e.event.as_ref().map(|e| e.name))
        .collect()
}

#[test]
fn goodbye_uses_the_remote_peer_and_typed_code() {
    let p = processor(EventConfig::default(), "topics: {}\n").unwrap();
    let line = format!(
        r#"{{"Timestamp":"2026-12-02T00:00:00.000000000Z","Type":"REQUEST_GOODBYE","PeerID":"{PEER}","PayloadType":"map","Data":{{"Code":["uint64",129],"Reason":["string","too many peers"]}}}}"#
    );
    let out = p
        .handle_hermes_event(&TraceEvent::from_json_line(&line).unwrap())
        .unwrap();
    let event = &out[0][0];
    let Some(Data::Libp2pTraceGoodbye(goodbye)) = &event.data else {
        panic!("unexpected data {:?}", event.data);
    };
    assert_eq!(goodbye.remote_peer.as_ref().unwrap().value, PEER);
    assert_eq!(goodbye.code.unwrap().value, 129);

    let untyped = line.replace(r#"["uint64",129]"#, r#"["int",129]"#);
    assert!(
        p.handle_hermes_event(&TraceEvent::from_json_line(&untyped).unwrap())
            .is_err()
    );
}

#[test]
fn rpc_parent_is_only_sent_with_children() {
    let events = EventConfig {
        recv_rpc_enabled: true,
        rpc_meta_control_graft_enabled: true,
        ..EventConfig::default()
    };
    let p = processor(
        events,
        "topics:\n  \".*\":\n    totalShards: 1\n    activeShards: [0]\n",
    )
    .unwrap();
    let rpc = |control: &str| {
        format!(
            r#"{{"Timestamp":"2026-12-02T00:00:00Z","Type":"RECV_RPC","PeerID":"{PEER}","PayloadType":"RpcMeta","Data":{{"PeerID":"{PEER}","Control":{control}}}}}"#
        )
    };
    let empty = p
        .handle_hermes_event(&TraceEvent::from_json_line(&rpc("{}")).unwrap())
        .unwrap();
    assert_eq!(names(&empty), Vec::<i32>::new());

    let grafts = p
        .handle_hermes_event(
            &TraceEvent::from_json_line(&rpc(
                r#"{"Graft":[{"TopicID":"/eth2/x/beacon_block/ssz_snappy"},{"TopicID":""}]}"#,
            ))
            .unwrap(),
        )
        .unwrap();
    assert_eq!(
        names(&grafts),
        vec![
            Name::Libp2pTraceRecvRpc as i32,
            Name::Libp2pTraceRpcMetaControlGraft as i32
        ]
    );
}

#[test]
fn clock_drift_shifts_event_time_and_is_reported_in_whole_milliseconds() {
    let drift = Arc::new(AtomicI64::new(1_500_000));
    let p = processor_with_drift(EventConfig::default(), "topics: {}\n", drift.clone()).unwrap();
    let line = format!(
        r#"{{"Timestamp":"2026-12-02T00:00:00.000000000Z","Type":"REQUEST_GOODBYE","PeerID":"{PEER}","PayloadType":"map","Data":{{"Code":["uint64",1],"Reason":["string","bye"]}}}}"#
    );
    let event = TraceEvent::from_json_line(&line).unwrap();

    let time_and_drift = || {
        let out = p.handle_hermes_event(&event).unwrap();
        let decorated = &out[0][0];
        let time = decorated.event.as_ref().unwrap().date_time.unwrap();
        let client = decorated.meta.as_ref().unwrap().client.as_ref().unwrap();
        (
            time.seconds,
            time.nanos,
            client.clock_drift,
            client.clock_drift_ms.as_ref().map(|d| d.value),
        )
    };

    let (seconds, nanos, reported, reported_ms) = time_and_drift();
    assert_eq!((nanos, reported, reported_ms), (1_500_000, 1, Some(1)));

    drift.store(-2_000_000, Ordering::Relaxed);
    assert_eq!(
        time_and_drift(),
        (seconds - 1, 998_000_000, (-2_i64) as u64, Some(-2))
    );
}

#[test]
fn dropped_rpcs_carry_drop_rpc_additional_data() {
    let events = EventConfig {
        drop_rpc_enabled: true,
        rpc_meta_control_graft_enabled: true,
        ..EventConfig::default()
    };
    let p = processor(
        events,
        "topics:\n  \".*\":\n    totalShards: 1\n    activeShards: [0]\n",
    )
    .unwrap();
    let line = format!(
        r#"{{"Timestamp":"2026-12-02T00:00:00Z","Type":"DROP_RPC","PeerID":"{PEER}","PayloadType":"RpcMeta","Data":{{"PeerID":"{PEER}","Control":{{"Graft":[{{"TopicID":"/eth2/x/beacon_block/ssz_snappy"}}]}}}}}}"#
    );
    let out = p
        .handle_hermes_event(&TraceEvent::from_json_line(&line).unwrap())
        .unwrap();
    let root = &out[0][0];
    assert_eq!(root.event.as_ref().unwrap().name, Name::Libp2pTraceDropRpc as i32);
    let additional = root
        .meta
        .as_ref()
        .and_then(|m| m.client.as_ref())
        .and_then(|c| c.additional_data.as_ref());
    assert!(
        matches!(additional, Some(AdditionalData::Libp2pTraceDropRpc(_))),
        "{additional:?}"
    );
}

#[test]
fn messages_seen_before_their_slot_starts_report_no_propagation_delay() {
    let events = EventConfig {
        gossip_sub_partial_data_column_enabled: true,
        ..EventConfig::default()
    };
    let p = processor(
        events,
        "topics:\n  \".*\":\n    totalShards: 1\n    activeShards: [0]\n",
    )
    .unwrap();
    let wallclock_slot = 15_778_798;
    let line = format!(
        r#"{{"Timestamp":"2026-12-02T00:00:00Z","Type":"GOSSIPSUB_PARTIAL_DATA_COLUMN","PeerID":"{PEER}","Topic":"/eth2/x/data_column_sidecar_1/ssz_snappy","PayloadType":"PartialDataColumn","Data":{{"PeerID":"{PEER}","Topic":"/eth2/x/data_column_sidecar_1/ssz_snappy","MsgID":"m","Slot":{}}}}}"#,
        wallclock_slot + 2
    );
    let out = p
        .handle_hermes_event(&TraceEvent::from_json_line(&line).unwrap())
        .unwrap();
    let Some(AdditionalData::Libp2pTraceGossipsubPartialDataColumn(extra)) = out[0][0]
        .meta
        .as_ref()
        .and_then(|m| m.client.as_ref())
        .and_then(|c| c.additional_data.clone())
    else {
        panic!("unexpected event {:?}", out[0][0]);
    };
    assert_eq!(
        extra.wallclock_slot.unwrap().number.unwrap().value,
        wallclock_slot
    );
    assert_eq!(extra.propagation.unwrap().slot_start_diff.unwrap().value, 0);
}
