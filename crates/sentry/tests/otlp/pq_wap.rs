use super::*;

const NEVER: u32 = u32::MAX;
const TAG: &str = "0xabababababababababababababababab";

fn wap_rows() -> [Json; 7] {
    serde_json::from_str(include_str!("pq/wap-06.json")).unwrap()
}

fn batch(records: &[Json]) -> ExportLogsServiceRequest {
    ExportLogsServiceRequest {
        resource_logs: records
            .iter()
            .flat_map(|r| logs_request(r).resource_logs)
            .collect(),
    }
}

#[tokio::test]
async fn wap_admits_late_contexts_and_keeps_distinct_retry_digests() {
    let [origin, receiver, incomplete, complete, service, duty, processed] = wap_rows();
    let mut conflict = service.clone();
    conflict["data"]["response_offsets_us"][0] = json!(0);
    let h = Harness::start().await;

    let response = h
        .logs()
        .await
        .export(batch(&[
            processed,
            duty,
            service.clone(),
            service,
            conflict,
            incomplete,
            complete,
            receiver,
            origin,
        ]))
        .await
        .unwrap()
        .into_inner();
    assert!(response.partial_success.is_none(), "{response:?}");
    let [
        processed,
        duty,
        service,
        retry,
        conflict,
        incomplete,
        complete,
        receiver,
        origin,
    ] = h.take_events().try_into().unwrap();
    let Some(EventData::OtelPqAggregateProcessed(processed)) = processed.data else {
        panic!("processed")
    };
    assert_eq!(
        processed
            .wap_suppression_ready
            .unwrap()
            .time
            .unwrap()
            .mono_ns
            .unwrap()
            .value,
        324_000_000
    );
    assert_eq!(
        processed.usable.unwrap().time.unwrap().mono_ns.unwrap().value,
        333_000_000
    );
    let Some(EventData::OtelPqDutyCompleted(duty)) = duty.data else {
        panic!("duty")
    };
    let suppressed = duty.wap_suppression.unwrap();
    assert_eq!(suppressed.decision, "suppress");
    assert_eq!(suppressed.checked.unwrap().mono_ns.unwrap().value, 375_000_000);
    assert_eq!(suppressed.covering_message.unwrap().slot.unwrap().value, 1000);

    let services = [service, retry, conflict].map(|e| {
        let Some(EventData::OtelPqWapService(wap)) = e.data else {
            panic!("service")
        };
        assert_eq!(e.event.unwrap().name, Name::OtelPqWapService as i32);
        assert_eq!(wap.requested_indices, [0, 1]);
        assert_eq!(wap.request_tag, TAG);
        assert_eq!(
            wap.terminal.as_ref().unwrap().unix_ns.as_ref().unwrap().value,
            1_800_000_010_232_000_000
        );
        wap
    });
    assert_eq!(services[0].response_offsets_us, [1000, NEVER]);
    assert_eq!(services[2].response_offsets_us, [0, NEVER]);
    let digests = services.map(|e| e.envelope.unwrap().record_digest);
    assert_ne!(digests[0], "");
    assert_eq!(digests[0], digests[1]);
    assert_ne!(digests[0], digests[2]);

    let Some(EventData::OtelPqAggregateReceiveIncomplete(incomplete)) = incomplete.data else {
        panic!("incomplete")
    };
    let incomplete = incomplete.wap_requests.unwrap();
    assert_eq!(incomplete.sample, "ordinary");
    assert_eq!(incomplete.retries[..3], [0, 1, 0]);
    assert_eq!(incomplete.timeouts[..3], [0, 1, 0]);
    let Some(EventData::OtelPqAggregateReceived(complete)) = complete.data else {
        panic!("complete")
    };
    let requests = complete.wap_requests.unwrap();
    assert_eq!(requests.sample, "both");
    assert_eq!(requests.started.unwrap().mono_ns.unwrap().value, 225_000_000);
    assert_ne!(
        complete
            .waggle_progress
            .unwrap()
            .first_valid_piece
            .unwrap()
            .time
            .unwrap()
            .mono_ns
            .unwrap()
            .value,
        225_000_000
    );
    assert_eq!(requests.first_available_us[..3], [0, 1000, NEVER]);
    assert_eq!(requests.first_request_us[..3], [2000, 2000, NEVER]);
    assert_eq!(requests.first_write_us[..3], [3000, 3000, NEVER]);
    assert_eq!(requests.first_write_tags[..3], [TAG, TAG, ""]);

    for context in [receiver, origin] {
        let Some(EventData::OtelPqContext(context)) = context.data else {
            panic!("context")
        };
        assert_eq!(
            context
                .aggregate_transports
                .unwrap()
                .waggle
                .unwrap()
                .dissemination_policy
                .unwrap()
                .push_phase_ms
                .unwrap()
                .value,
            0
        );
        let wap = context.wap.unwrap();
        assert_eq!(wap.requests.unwrap().coverage, "observed");
        assert_eq!(wap.request_writes.unwrap().description, "Final frame flush.");
        assert_eq!(wap.suppression_ready.unwrap().coverage, "observed");
        assert_eq!(wap.suppression.unwrap().coverage, "observed");
        assert_eq!(wap.service.unwrap().coverage, "observed");
    }
}

#[tokio::test]
async fn wap_preserves_omission_missing_markers_and_independent_suppression() {
    let [
        _,
        mut context,
        mut incomplete,
        mut complete,
        mut service,
        mut duty,
        mut processed,
    ] = wap_rows();
    for key in ["request_writes", "service"] {
        context["data"]["wap"][key]["coverage"] = json!("disabled");
    }
    incomplete["data"]["wap_requests"]["first_available_us"] = json!({"missing": "not_exposed"});
    incomplete["data"]["wap_requests"]["first_write_us"] = json!({"missing": "not_exposed"});
    let pull = complete["data"]["wap_requests"].as_object_mut().unwrap();
    pull.remove("first_write_us");
    pull.remove("first_write_tags");
    pull.get_mut("providers_at_request").unwrap()[0] = json!(65535);
    service["data"].as_object_mut().unwrap().remove("request_tag");
    duty["data"]["wap_suppression"]
        .as_object_mut()
        .unwrap()
        .remove("covering_message");
    duty["data"]["wap_suppression"]["checked"]["process_id"] = service["process_id"].clone();
    duty["data"]["wap_suppression"]["checked"]["mono_ns"] = json!("9000000000");
    processed["data"]["pool_outcome"] = json!("error");
    processed["data"]["pool_reason"] = json!("pool_error");
    processed["data"]["usable"] = json!({"missing": "not_reached"});
    let missing = ["not_reached", "not_exposed", "not_applicable"].map(|reason| {
        let mut e = processed.clone();
        e["data"]["wap_suppression_ready"] = json!({"missing": reason});
        e
    });
    let bare = {
        let mut e = processed.clone();
        e["data"].as_object_mut().unwrap().remove("wap_suppression_ready");
        e
    };
    let mut proceed = wire06_fixture("pq.duty_completed", |data| {
        data["kind"] == "committee" && data["outcome"] == "published"
    });
    proceed["data"]["wap_suppression"] =
        json!({"checked": proceed["data"]["published_at"], "decision": "proceed"});
    let h = Harness::start().await;
    let response = h
        .logs()
        .await
        .export(batch(&[
            context,
            incomplete,
            complete,
            service,
            duty,
            proceed,
            processed,
            bare,
            missing[0].clone(),
            missing[1].clone(),
            missing[2].clone(),
        ]))
        .await
        .unwrap()
        .into_inner();
    assert!(response.partial_success.is_none(), "{response:?}");

    let mut events = h.take_events().into_iter().map(|event| event.data.unwrap());
    let Some(EventData::OtelPqContext(context)) = events.next() else {
        panic!("context")
    };
    assert_eq!(context.wap.unwrap().service.unwrap().coverage, "disabled");
    let Some(EventData::OtelPqAggregateReceiveIncomplete(incomplete)) = events.next() else {
        panic!("incomplete")
    };
    let incomplete = incomplete.wap_requests.unwrap();
    assert_eq!(incomplete.first_available_us, Vec::<u32>::new());
    assert_eq!(incomplete.first_available_us_missing, "not_exposed");
    assert_eq!(incomplete.first_write_us, Vec::<u32>::new());
    assert_eq!(incomplete.first_write_us_missing, "not_exposed");
    let Some(EventData::OtelPqAggregateReceived(complete)) = events.next() else {
        panic!("complete")
    };
    let complete = complete.wap_requests.unwrap();
    assert_eq!(complete.first_write_us, Vec::<u32>::new());
    assert_eq!(complete.first_write_us_missing, "");
    assert_eq!(complete.providers_at_request[..3], [65535, 2, 0]);
    let Some(EventData::OtelPqWapService(service)) = events.next() else {
        panic!("service")
    };
    assert_eq!(service.request_tag, "");
    let Some(EventData::OtelPqDutyCompleted(duty)) = events.next() else {
        panic!("duty")
    };
    assert!(duty.wap_suppression.unwrap().covering_message.is_none());
    let Some(EventData::OtelPqDutyCompleted(proceed)) = events.next() else {
        panic!("proceed")
    };
    assert_eq!(proceed.wap_suppression.unwrap().decision, "proceed");
    let Some(EventData::OtelPqAggregateProcessed(pooled)) = events.next() else {
        panic!("pool error")
    };
    assert_eq!(pooled.pool_outcome, "error");
    assert!(pooled.wap_suppression_ready.unwrap().time.is_some());
    let Some(EventData::OtelPqAggregateProcessed(bare)) = events.next() else {
        panic!("bare")
    };
    assert!(bare.wap_suppression_ready.is_none());
    for (event, reason) in events.zip(["not_reached", "not_exposed", "not_applicable"]) {
        let EventData::OtelPqAggregateProcessed(event) = event else {
            panic!("processed")
        };
        let point = event.wap_suppression_ready.unwrap();
        assert!(point.time.is_none());
        assert_eq!(point.missing, reason);
    }
}

#[tokio::test]
async fn malformed_wap_attachments_do_not_reject_other_records() {
    let [_, receiver, incomplete, complete, service, duty, processed] = wap_rows();
    let cases = [
        (&receiver, "/data/wap/requests/coverage", json!("disabled")),
        (&receiver, "/data/wap/service/description", Json::Null),
        (&complete, "/data/wap_requests/first_request_us/0", json!(NEVER)),
        (
            &complete,
            "/data/wap_requests/first_available_us/0",
            json!(u64::from(NEVER) + 1),
        ),
        (&complete, "/data/wap_requests/first_write_us/0", json!(1000)),
        (
            &complete,
            "/data/wap_requests/first_write_tags/0",
            json!("peer-id"),
        ),
        (
            &complete,
            "/data/wap_requests/first_write_us",
            json!({"missing": "not_exposed"}),
        ),
        (
            &complete,
            "/data/wap_requests/providers_at_request/0",
            json!(65536),
        ),
        (
            &complete,
            "/data/wap_requests/first_request_us",
            json!(vec![0; 63]),
        ),
        (&complete, "/data/wap_requests/timeouts/0", json!(2)),
        (
            &complete,
            "/data/wap_requests/started/mono_ns",
            json!("299000000"),
        ),
        (
            &incomplete,
            "/data/wap_requests/first_available_us/1",
            json!(110_001),
        ),
        (&service, "/data/requested_indices", json!([1, 0])),
        (&service, "/data/requested_indices", json!([1, 1])),
        (&service, "/data/requested_indices", json!([0, 64])),
        (&service, "/data/response_offsets_us", json!([1000])),
        (&service, "/data/response_offsets_us/1", json!(2001)),
        (&service, "/data/terminal/unix_ns", json!("1800000010232000001")),
        (
            &service,
            "/data/request_received/process_id",
            receiver["process_id"].clone(),
        ),
        (&duty, "/data/wap_suppression/checked/mono_ns", json!("400000001")),
        (&duty, "/data/wap_suppression/covering_message/slot", json!(1001)),
        (&duty, "/data/wap_suppression/decision", json!("proceed")),
        (
            &processed,
            "/data/wap_suppression_ready/mono_ns",
            json!("304999999"),
        ),
        (
            &processed,
            "/data/wap_suppression_ready/mono_ns",
            json!("334000001"),
        ),
        (
            &processed,
            "/data/wap_suppression_ready",
            json!({"missing": "unknown"}),
        ),
    ];
    let h = Harness::start().await;
    let mut client = h.logs().await;
    for (base, pointer, value) in cases {
        let mut broken = base.clone();
        *broken.pointer_mut(pointer).unwrap() = value;
        let response = client
            .export(batch(&[broken, service.clone()]))
            .await
            .unwrap()
            .into_inner();
        let rejected = response
            .partial_success
            .unwrap_or_else(|| panic!("accepted {pointer}"));
        assert_eq!(rejected.rejected_log_records, 1, "{pointer}: {rejected:?}");
        assert_eq!(h.take_events().len(), 1, "{pointer}");
    }
}
