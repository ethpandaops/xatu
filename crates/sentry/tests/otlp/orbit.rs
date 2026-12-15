use super::*;

const SPEC_EXAMPLES: &[u8] = include_bytes!("orbit/examples.pb");
const SPEC_INVALID: &[u8] = include_bytes!("orbit/invalid.pb");
const RULE_CASES: &str = include_str!("orbit/cases.json");
const VC: &str = "7c777777-7777-4777-8777-777777777777";
const BN: &str = "8b888888-8888-4888-8888-888888888888";
const VERIFIER: &str = "9c999999-9999-4999-8999-999999999999";

fn single_log(
    source: &ExportLogsServiceRequest,
    name: &str,
    process: &str,
    seq: i64,
) -> ExportLogsServiceRequest {
    let mut request = source.clone();
    for res in &mut request.resource_logs {
        for scope in &mut res.scope_logs {
            scope.log_records.retain(|log| {
                log.event_name == name
                    && res
                        .resource
                        .as_ref()
                        .unwrap()
                        .attributes
                        .iter()
                        .any(|kv| kv.key == "service.instance.id" && kv.value == string("", process).value)
                    && log.attributes.iter().any(|kv| {
                        kv.key == "eth.telemetry.event_seq"
                            && kv.value.as_ref().and_then(|value| value.value.as_ref())
                                == Some(&Value::IntValue(seq))
                    })
            });
        }
        res.scope_logs.retain(|scope| !scope.log_records.is_empty());
    }
    request.resource_logs.retain(|res| !res.scope_logs.is_empty());
    assert_eq!(request.resource_logs.len(), 1);
    assert_eq!(request.resource_logs[0].scope_logs[0].log_records.len(), 1);
    request
}

fn first_log(request: &mut ExportLogsServiceRequest) -> &mut LogRecord {
    &mut request.resource_logs[0].scope_logs[0].log_records[0]
}

#[tokio::test]
async fn orbit_reference_requests_admit_all_event_types_and_preserve_values() {
    let h = Harness::start().await;
    let mut request = ExportLogsServiceRequest::decode(SPEC_EXAMPLES).unwrap();
    request.resource_logs.reverse();
    for resource in &mut request.resource_logs {
        for scope in &mut resource.scope_logs {
            scope.log_records.reverse();
        }
    }
    for log in request
        .resource_logs
        .iter_mut()
        .flat_map(|r| &mut r.scope_logs)
        .flat_map(|s| &mut s.log_records)
    {
        log.body = string("", "Orbit contract fixture").value;
    }
    let (status, body) = h
        .post(
            "/v1/logs",
            "application/x-protobuf",
            None,
            request.encode_to_vec(),
        )
        .await;
    assert_eq!(status, 200);
    let response =
        opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceResponse::decode(body.as_slice())
            .unwrap();
    assert!(response.partial_success.is_none(), "{response:?}");

    let events = h.take_events();
    assert_eq!(events.len(), 26);
    let names: Vec<_> = events
        .iter()
        .map(|e| Name::try_from(e.event.as_ref().unwrap().name).unwrap())
        .collect();
    for (name, count) in [
        (Name::OtelOrbitContext, 3),
        (Name::OtelOrbitDutyScheduled, 6),
        (Name::OtelOrbitDutyCompleted, 6),
        (Name::OtelOrbitProposalAttempt, 3),
        (Name::OtelOrbitBlockVerification, 6),
        (Name::OtelClObjectPublication, 1),
        (Name::OtelClObjectProcessed, 1),
    ] {
        assert_eq!(
            names.iter().filter(|actual| **actual == name).count(),
            count,
            "{name:?}"
        );
    }
    let matches_ref =
        |seen_proc: &str, seen_seq: Option<&xatu_proto::pbjson_types::UInt64Value>, proc: &str, seq: u64| {
            seen_proc == proc && seen_seq.is_some_and(|seen| seen.value == seq)
        };
    for event in events {
        match event.data.unwrap() {
            EventData::OtelOrbitContext(ctx) => {
                let e = ctx.envelope.unwrap();
                assert_eq!(ctx.fork_digest, "0x00000001");
                assert_eq!(ctx.clock.unwrap().source_process_id, e.process_id);
                assert_eq!(
                    ctx.signature_limits.unwrap().xmss_signature_bytes.unwrap().value,
                    2264
                );
                assert_eq!(e.mode, "production");
            }
            EventData::OtelOrbitDutyScheduled(duty) if duty.duty.as_ref().unwrap().id == "success-duty" => {
                assert_eq!(duty.duty.unwrap().process_id, VC);
                assert_eq!(duty.revision.unwrap().value, 0);
                assert_eq!(
                    duty.scheduled_publish_unix_ns.unwrap().value,
                    1_800_000_000_000_000_000
                );
                assert_eq!(duty.known.unwrap().mono_ns.unwrap().value, 99_990_000_000);
            }
            EventData::OtelOrbitDutyCompleted(duty) if duty.outcome == "published" => {
                assert!(duty.deadline_unix_ns.is_none());
                assert_eq!(duty.cl_publication.unwrap().reference.unwrap().id, "origin-83");
                let publication = duty.published_at.unwrap().time.unwrap();
                assert_eq!(publication.process_id, BN);
                assert_eq!(publication.unix_ns.unwrap().value, 1_800_000_000_061_000_000);
            }
            EventData::OtelOrbitDutyCompleted(duty) if duty.outcome == "missed_deadline" => {
                assert_eq!(duty.error_type, "deadline");
                assert_eq!(duty.deadline_unix_ns.unwrap().value, 1_800_000_012_250_000_000);
                assert_eq!(duty.published_at.unwrap().missing, "not_reached");
            }
            EventData::OtelOrbitProposalAttempt(proposal)
                if proposal.attempt.as_ref().unwrap().id == "packed" =>
            {
                let duty = proposal.duty.unwrap();
                assert_eq!(duty.duty.unwrap().process_id, VC);
                assert_eq!(duty.revision.unwrap().value, 0);
                assert_eq!(
                    proposal.parent_root.unwrap().root,
                    format!("0x{}", "a3".repeat(32))
                );
                let packing = proposal.packing.unwrap();
                assert_eq!(packing.eligible.unwrap().scope, "examined");
                assert_eq!(packing.selected.unwrap().core.unwrap().count.unwrap().value, 224);
                let slashings = packing.attester_slashing.unwrap();
                assert_eq!(slashings.reserved.unwrap().count.unwrap().value, 4);
                assert_eq!(slashings.selected.unwrap().count.unwrap().value, 2);
            }
            EventData::OtelOrbitBlockVerification(verification) => {
                let e = verification.envelope.unwrap();
                if matches_ref(&e.process_id, e.event_seq.as_ref(), VERIFIER, 6) {
                    assert_eq!(verification.cache_hits.unwrap().count.unwrap().value, 0);
                    assert_eq!(verification.started.unwrap().missing, "not_applicable");
                } else if matches_ref(&e.process_id, e.event_seq.as_ref(), VERIFIER, 3) {
                    let cache = verification.cache_hits.unwrap();
                    assert!(cache.count.is_none());
                    assert_eq!(cache.missing, "not_exposed");
                    assert_eq!(verification.fresh_verifications.unwrap().count.unwrap().value, 7);
                    assert_eq!(verification.error_type, "invalid_signature");
                }
            }
            _ => {}
        }
    }
}

#[tokio::test]
async fn orbit_reference_rejections_and_invalid_otlp_shapes_are_reported() {
    let h = Harness::start().await;
    let mut rpc = h.logs().await;
    let invalid = ExportLogsServiceRequest::decode(SPEC_INVALID).unwrap();
    let result = rpc.export(invalid).await.unwrap().into_inner();
    let rejected = result.partial_success.unwrap();
    assert_eq!(rejected.rejected_log_records, 23, "{rejected:?}");
    assert_eq!(h.take_events(), [] as [DecoratedEvent; 0]);

    let source = ExportLogsServiceRequest::decode(SPEC_EXAMPLES).unwrap();
    let packed = single_log(&source, "eth.orbit.proposal_attempt", BN, 4);
    let mut unsupported = packed.clone();
    let log = first_log(&mut unsupported);
    log.attributes
        .retain(|kv| kv.key != "eth.telemetry.schema_version");
    log.attributes
        .push(string("eth.telemetry.schema_version", "eth.telemetry/0.5"));
    let reply = rpc.export(unsupported).await.unwrap().into_inner();
    assert!(reply.partial_success.is_none());
    assert_eq!(h.take_events(), [] as [DecoratedEvent; 0]);

    let malformed = [
        (string("eth.orbit.packing", "{}"), true, "want a map"),
        (
            string("eth.orbit.parent_root", "unexpected"),
            false,
            "duplicate key",
        ),
        (
            string("pq.attempt", "unexpected"),
            false,
            "different telemetry family",
        ),
        (
            string("eth.orbit.error.type", "invalid_signature"),
            false,
            "outside the orbit payload",
        ),
        (
            KeyValue {
                key: "eth.orbit.parent_root".into(),
                value: None,
                ..Default::default()
            },
            true,
            "no value",
        ),
    ];
    for (attribute, replace, want) in malformed {
        let mut request = packed.clone();
        let log = first_log(&mut request);
        if replace {
            log.attributes.retain(|kv| kv.key != attribute.key);
        }
        log.attributes.push(attribute);
        let rejected = rpc
            .export(request)
            .await
            .unwrap()
            .into_inner()
            .partial_success
            .unwrap();
        assert_eq!(rejected.rejected_log_records, 1);
        assert!(
            rejected.error_message.to_lowercase().contains(want),
            "{rejected:?}"
        );
    }
    let mut cl = single_log(&source, "eth.cl.object_publication", BN, 5);
    first_log(&mut cl)
        .attributes
        .push(string("eth.orbit.parent_root", "unexpected"));
    let rejected = rpc
        .export(cl)
        .await
        .unwrap()
        .into_inner()
        .partial_success
        .unwrap();
    assert_eq!(rejected.rejected_log_records, 1);
    assert!(
        rejected
            .error_message
            .contains("Orbit attribute on a different event family")
    );
    assert_eq!(h.take_events(), [] as [DecoratedEvent; 0]);
}

#[tokio::test]
async fn orbit_rule_cases_match_the_reference_verdicts() {
    let h = Harness::start().await;
    let mut rpc = h.logs().await;
    let cases: Json = serde_json::from_str(RULE_CASES).unwrap();
    let mut counts = [0, 0];
    for (list, valid) in [("valid", true), ("invalid", false)] {
        for case in cases[list].as_array().unwrap() {
            let record = &case["record"];
            let name = record["event_name"].as_str().unwrap();
            let what = format!("{list} {}: {}", case["rule"], case["case"]);
            let mut request = logs_request(record);
            if let Some(error_type) = case.get("error_type") {
                let log = first_log(&mut request);
                log.attributes.retain(|kv| kv.key != "error.type");
                if let Some(error_type) = error_type.as_str() {
                    log.attributes.push(string("error.type", error_type));
                }
            }
            let response = rpc.export(request).await.unwrap().into_inner();
            let events = h.take_events();
            if valid {
                assert!(response.partial_success.is_none(), "{what}: {response:?}");
                let [event] = events.as_slice() else {
                    panic!("{what}: {} events", events.len());
                };
                let want = format!(
                    "OTEL_{}",
                    name.trim_start_matches("eth.").replace('.', "_").to_uppercase()
                );
                let got = Name::try_from(event.event.as_ref().unwrap().name).unwrap();
                assert_eq!(got.as_str_name(), want, "{what}");
            } else {
                let rejected = response.partial_success.unwrap_or_default();
                assert_eq!(rejected.rejected_log_records, 1, "{what}: accepted");
                let field = case["field"].as_str().unwrap();
                assert!(
                    rejected
                        .error_message
                        .starts_with(&format!("{name}: {name}: orbit.{field}: ")),
                    "{what}: {}",
                    rejected.error_message
                );
                assert_eq!(events, [] as [DecoratedEvent; 0], "{what}");
            }
            counts[usize::from(!valid)] += 1;
        }
    }
    assert_eq!(counts, [11, 27]);
}

#[tokio::test]
async fn orbit_digest_collapses_export_retries_and_separates_conflicting_payloads() {
    let h = Harness::start().await;
    let mut rpc = h.logs().await;
    let source = ExportLogsServiceRequest::decode(SPEC_EXAMPLES).unwrap();
    let request = single_log(&source, "eth.orbit.proposal_attempt", BN, 4);
    let mut retry = request.clone();
    let log = first_log(&mut retry);
    log.observed_time_unix_nano += 1;
    log.attributes.reverse();
    if let Some(Value::KvlistValue(map)) = log
        .attributes
        .iter_mut()
        .find(|attribute| attribute.key == "eth.orbit.packing")
        .and_then(|attribute| attribute.value.as_mut())
        .and_then(|value| value.value.as_mut())
    {
        map.values.reverse();
    }
    let mut conflict = retry.clone();
    let root = format!("0x{}", "42".repeat(32));
    let log = first_log(&mut conflict);
    log.attributes.retain(|kv| kv.key != "eth.orbit.parent_root");
    log.attributes.push(string("eth.orbit.parent_root", &root));
    let mut digests = Vec::new();
    for request in [request, retry, conflict] {
        let response = rpc.export(request).await.unwrap().into_inner();
        assert!(response.partial_success.is_none(), "{response:?}");
        let events = h.take_events();
        let Some(EventData::OtelOrbitProposalAttempt(attempt)) = events[0].data.as_ref() else {
            panic!("expected Orbit proposal attempt")
        };
        let digest = &attempt.envelope.as_ref().unwrap().record_digest;
        assert_eq!(digest.len(), 64);
        digests.push(digest.clone());
    }
    assert_eq!(digests[0], digests[1]);
    assert_ne!(digests[0], digests[2]);
}

#[tokio::test]
async fn orbit_admits_lighthouse_exporter_capture() {
    let request = include_bytes!("orbit/lighthouse.pb");
    let h = Harness::start().await;
    let (status, body) = h
        .post("/v1/logs", "application/x-protobuf", None, request.to_vec())
        .await;
    assert_eq!(status, 200);
    let response =
        opentelemetry_proto::tonic::collector::logs::v1::ExportLogsServiceResponse::decode(body.as_slice())
            .unwrap();
    assert!(response.partial_success.is_none(), "{response:?}");
    let events = h.take_events();
    assert_eq!(events.len(), 64);
    let mut orbit = Vec::new();
    for event in events {
        match event.data.unwrap() {
            EventData::OtelOrbitContext(context) => {
                assert_eq!(context.signature_limits.unwrap().total.unwrap().value, 1024);
                orbit.push(Name::OtelOrbitContext);
            }
            EventData::OtelOrbitDutyScheduled(duty) => {
                assert_eq!(duty.revision.unwrap().value, 0);
                orbit.push(Name::OtelOrbitDutyScheduled);
            }
            EventData::OtelOrbitDutyCompleted(duty) => {
                assert_eq!(duty.error_type, "signing");
                assert_eq!(duty.proposal_attempt.unwrap().missing, "not_exposed");
                orbit.push(Name::OtelOrbitDutyCompleted);
            }
            EventData::OtelOrbitProposalAttempt(proposal) => {
                assert_eq!(proposal.parent_root.unwrap().root, format!("0x{:064x}", 2));
                if proposal.outcome == "built" {
                    let packing = proposal.packing.unwrap();
                    assert_eq!(packing.selected.unwrap().core.unwrap().count.unwrap().value, 224);
                }
                orbit.push(Name::OtelOrbitProposalAttempt);
            }
            EventData::OtelOrbitBlockVerification(verification) => {
                if verification.outcome == "invalid" {
                    assert_eq!(verification.fresh_verifications.unwrap().count.unwrap().value, 15);
                    assert_eq!(verification.cache_hits.unwrap().count.unwrap().value, 0);
                    assert_eq!(verification.error_type, "invalid_signature");
                }
                orbit.push(Name::OtelOrbitBlockVerification);
            }
            _ => {}
        }
    }
    orbit.sort();
    let mut expected = vec![
        Name::OtelOrbitContext,
        Name::OtelOrbitDutyScheduled,
        Name::OtelOrbitDutyCompleted,
        Name::OtelOrbitProposalAttempt,
        Name::OtelOrbitProposalAttempt,
        Name::OtelOrbitBlockVerification,
        Name::OtelOrbitBlockVerification,
        Name::OtelOrbitBlockVerification,
    ];
    expected.sort();
    assert_eq!(orbit, expected);
}
