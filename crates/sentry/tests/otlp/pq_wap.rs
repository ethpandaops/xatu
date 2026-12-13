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

fn acceleration_rows() -> [Json; 4] {
    serde_json::from_str(include_str!("pq/wap-acceleration-06.json")).unwrap()
}

#[tokio::test]
async fn acceleration_keeps_eligible_controls_active_and_incomplete_trackers() {
    let [context, control, active, incomplete] = acceleration_rows();
    let mut conflict = active.clone();
    conflict["data"]["wap_acceleration"]["max_outstanding_per_peer"] = json!(8);
    let h = Harness::start().await;
    let response = h
        .logs()
        .await
        .export(batch(&[
            control,
            active.clone(),
            active,
            conflict,
            incomplete,
            context,
        ]))
        .await
        .unwrap()
        .into_inner();
    assert!(response.partial_success.is_none(), "{response:?}");
    let [control, active, retry, conflict, incomplete, context] = h.take_events().try_into().unwrap();

    let Some(EventData::OtelPqContext(context)) = context.data else {
        panic!("context")
    };
    let hook = context.wap.unwrap().acceleration.unwrap();
    assert_eq!(hook.coverage, "observed");
    assert_eq!(hook.strategies, ["baseline", "parallel", "redundant", "hedged"]);

    let Some(EventData::OtelPqAggregateReceived(control)) = control.data else {
        panic!("control")
    };
    let control = control.wap_acceleration.unwrap();
    assert_eq!(control.strategy, "baseline");
    assert!(control.activated_at.is_none());
    assert!(control.pieces_remaining_at_activation.is_none());
    assert_eq!(control.distinct_providers_used.unwrap().value, 0);

    let [active, retry, conflict] = [active, retry, conflict].map(|event| {
        let Some(EventData::OtelPqAggregateReceived(r)) = event.data else {
            panic!("receipt")
        };
        r
    });
    let digest = |r: &xatu_proto::xatu::telemetry::pq::AggregateReceived| {
        r.envelope.as_ref().unwrap().record_digest.clone()
    };
    assert_eq!(digest(&active), digest(&retry));
    assert_ne!(digest(&active), digest(&conflict));
    let a = active.wap_acceleration.unwrap();
    assert_eq!(a.strategy, "hedged");
    assert_eq!(a.duty.unwrap().id, "committee-duty-27");
    assert_eq!(a.duty_revision.unwrap().value, 1);
    assert_eq!(a.activated_at.unwrap().mono_ns.unwrap().value, 236_000_000);
    assert_eq!(a.pieces_remaining.unwrap().value, 64);
    assert_eq!(a.pieces_remaining_at_activation.unwrap().value, 61);
    assert_eq!(a.accelerated_requests, "0x0200000000000080");
    assert_eq!(a.redundant_requests, "0x0200000000000000");
    assert_eq!(a.first_request_batch_size[63], 2);
    assert_eq!(a.advertising_providers[1], 3);
    assert_eq!(a.max_concurrent_requests[1], 2);

    let Some(EventData::OtelPqAggregateReceiveIncomplete(incomplete)) = incomplete.data else {
        panic!("incomplete")
    };
    let a = incomplete.wap_acceleration.unwrap();
    assert_eq!(a.strategy, "parallel");
    assert_eq!(a.termination, "deadline");
    assert_eq!(a.duty_missing, "not_exposed");
    assert!(a.duty.is_none() && a.duty_revision.is_none() && a.activated_at.is_none());
    assert_eq!(a.max_provider_coverage_at_eligibility.unwrap().value, 0);
    assert_eq!(a.first_request_batch_size, Vec::<u32>::new());
    assert_eq!(a.first_request_batch_size_missing, "not_exposed");
}

#[tokio::test]
async fn acceleration_preserves_activation_without_accelerated_admissions() {
    let [_, _, mut row, _] = acceleration_rows();
    let a = &mut row["data"]["wap_acceleration"];
    a["strategy"] = json!("redundant");
    a["duty_revision"] = json!(0);
    a["max_provider_coverage_at_activation"] = json!({"missing": "not_exposed"});
    a["accelerated_requests"] = json!("0x0000000000000000");
    a["redundant_requests"] = json!("0x0000000000000000");
    a["distinct_providers_used"] = json!(0);

    let h = Harness::start().await;
    let response = h.logs().await.export(batch(&[row])).await.unwrap().into_inner();
    assert!(response.partial_success.is_none(), "{response:?}");
    let [event] = h.take_events().try_into().unwrap();
    let Some(EventData::OtelPqAggregateReceived(receipt)) = event.data else {
        panic!("receipt")
    };
    let a = receipt.wap_acceleration.unwrap();
    assert!(a.activated_at.is_some());
    assert_eq!(a.duty_revision.unwrap().value, 0);
    assert!(a.max_provider_coverage_at_activation.is_none());
    assert_eq!(a.max_provider_coverage_at_activation_missing, "not_exposed");
    assert_eq!(a.distinct_providers_used.unwrap().value, 0);
    assert_eq!(a.max_concurrent_requests[1], 2);
}

#[tokio::test]
async fn acceleration_rejects_only_inconsistent_records() {
    let [context, control, active, incomplete] = acceleration_rows();
    let mut bad = Vec::new();
    for (source, path, value) in [
        (
            &context,
            "/data/wap/acceleration/strategies",
            json!(["parallel", "parallel"]),
        ),
        (&context, "/data/wap/acceleration/strategies", json!(["unknown"])),
        (&context, "/data/wap/acceleration/coverage", json!("disabled")),
        (&active, "/data/wap_requests/sample", json!("ordinary")),
        (&active, "/data/wap_acceleration/strategy", json!("baseline")),
        (&active, "/data/wap_acceleration/strategy", json!("parallel")),
        (
            &active,
            "/data/wap_acceleration/max_outstanding_per_peer",
            json!(65536),
        ),
        (
            &active,
            "/data/wap_acceleration/eligible_at/mono_ns",
            json!("233999999"),
        ),
        (
            &active,
            "/data/wap_acceleration/activated_at/process_id",
            json!("55555555-5555-4555-8555-555555555555"),
        ),
        (
            &active,
            "/data/wap_acceleration/ended_at/mono_ns",
            json!("294999999"),
        ),
        (
            &active,
            "/data/wap_acceleration/pieces_remaining_at_activation",
            json!(62),
        ),
        (
            &active,
            "/data/wap_acceleration/max_provider_coverage_at_activation",
            json!(62),
        ),
        (
            &active,
            "/data/wap_acceleration/accelerated_requests",
            json!("0x020000000000008A"),
        ),
        (
            &active,
            "/data/wap_acceleration/accelerated_requests",
            json!("0x0300000000000080"),
        ),
        (
            &active,
            "/data/wap_acceleration/redundant_requests",
            json!("0x0100000000000000"),
        ),
        (
            &active,
            "/data/wap_acceleration/first_request_batch_size/1",
            json!(4),
        ),
        (
            &active,
            "/data/wap_acceleration/advertising_providers/1",
            json!(1),
        ),
        (
            &active,
            "/data/wap_acceleration/max_concurrent_requests/1",
            json!(1),
        ),
        (
            &active,
            "/data/wap_acceleration/max_concurrent_requests",
            json!(vec![0; 63]),
        ),
        (
            &active,
            "/data/wap_acceleration/distinct_providers_used",
            json!(4),
        ),
        (
            &incomplete,
            "/data/wap_acceleration/termination",
            json!("complete"),
        ),
        (
            &incomplete,
            "/data/wap_acceleration/termination",
            json!("tracker_closed"),
        ),
        (
            &control,
            "/data/wap_acceleration/distinct_providers_used",
            json!(1),
        ),
    ] {
        let mut row = source.clone();
        *row.pointer_mut(path).unwrap() = value;
        bad.push(row);
    }
    let mut unknown_duty = incomplete;
    unknown_duty["data"]["wap_acceleration"]["duty_revision"] = json!(0);
    bad.push(unknown_duty);
    let mut no_requests = active.clone();
    no_requests["data"]
        .as_object_mut()
        .unwrap()
        .remove("wap_requests");
    bad.push(no_requests);
    let mut overdue = active.clone();
    overdue["data"]["reconstruction_ready"] = json!({"missing":"not_exposed"});
    overdue["data"]["wap_acceleration"]["termination"] = json!("deadline");
    overdue["data"]["wap_acceleration"]["ended_at"]["mono_ns"] = json!("295001000");
    bad.push(overdue);
    let mut tie = active;
    tie["data"]["wap_requests"]["first_request_us"][63] = json!(50800);
    tie["data"]["wap_acceleration"]["first_request_batch_size"][1] = json!(1);
    tie["data"]["wap_acceleration"]["first_request_batch_size"][63] = json!(1);
    let mut late = tie.clone();
    late["data"]["wap_requests"]["first_request_us"][63] = json!(50801);
    bad.push(late);
    let n = bad.len() as i64;
    bad.push(tie);
    let h = Harness::start().await;
    let response = h.logs().await.export(batch(&bad)).await.unwrap().into_inner();
    assert_eq!(response.partial_success.unwrap().rejected_log_records, n);
    let [accepted] = h.take_events().try_into().unwrap();
    let Some(EventData::OtelPqAggregateReceived(r)) = accepted.data else {
        panic!("receipt")
    };
    assert_eq!(r.wap_requests.unwrap().first_request_us[63], 50800);
}
