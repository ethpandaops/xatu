use opentelemetry_proto::tonic::common::v1::any_value::Value;
use xatu_proto::{
    pbjson_types::UInt32Value,
    xatu::{
        decorated_event::Data,
        telemetry::pq::{
            AggregateProcessed, AggregatePublication, AggregateReceiveIncomplete, AggregateReceived,
            AggregateTransport, AggregateTransports, Context, DisseminationPolicy, DutyCompleted,
            IncompleteReceiveHook, Message, PieceProgressHook, Point, PublicationResult, PublishHook,
            ReconstructionHook, Ref, Sizes, Time, Vote, WaggleProgress,
        },
    },
};

use super::{
    events,
    types::{MISSING_KEY, NOT_EXPOSED, point, point_missing, point_time, reference, time_of, val},
    wap, wire05,
};
use crate::otlp::{
    decode::{Decoder, HEX, Object, ROOT, variant},
    record::{ERROR_TYPE_ATTRIBUTE, Record},
};

const WAGGLE: &str = "waggle";
const WOOF_RULE: &str = "woof-aggregate-id-v1";
const PIECE_FORMAT: &str = "woof_all_64_v1";
pub(super) const PIECE_COUNT: usize = 64;
const NOT_REACHED: &str = "not_reached";

pub(super) fn context(o: &Object<'_>, r: &Record<'_>) -> Context {
    let mut context = events::context_fields(o, r);
    context.instrumentation_revision = o.string("instrumentation_revision", true);
    context.hooks = o.object("hooks", true).map(|h| {
        let hooks = events::hook_fields(&h, String::new);
        h.done();
        hooks
    });
    context.aggregate_transports = aggregate_transports(o);
    context.wap = wap::context(o, context.aggregate_transports.as_ref());
    context.unavailable = events::context_unavailable(o);
    for (field, present) in [
        (
            "effective_prover_threads",
            context.effective_prover_threads.is_some(),
        ),
        ("prover_revision", !context.prover_revision.is_empty()),
        ("proof_parameters", context.proof_parameters.is_some()),
    ] {
        if !present && !context.unavailable.iter().any(|unavailable| unavailable == field) {
            o.fail("unavailable", format_args!("missing {field} must be declared"));
        }
    }
    context
}

pub(super) fn message_fields(o: &Object<'_>, allow_not_created: bool) -> Message {
    let mut m = Message {
        topic: o.string("topic", true),
        transport: o.enumeration("transport", true, &["gossipsub", WAGGLE]),
        ..Default::default()
    };
    if allow_not_created && o.has(MISSING_KEY) {
        m.missing = o.enumeration(MISSING_KEY, true, &["not_created"]);
    } else {
        match m.transport.as_str() {
            "gossipsub" => m.gossip_message_id = o.matching("gossip_message_id", true, &HEX),
            WAGGLE => {
                m.slot = o.uint("slot", true, 0);
                m.aggregator_index = o.uint("aggregator_index", true, 0);
                m.woof_header_root = o.matching("woof_header_root", true, &ROOT);
            }
            _ => {}
        }
    }
    o.done();
    m
}

fn message(o: &Object<'_>, allow_not_created: bool) -> Option<Message> {
    let m = o.object("message", true)?;
    Some(message_fields(&m, allow_not_created))
}

pub(super) fn aggregate_processed(o: &Object<'_>, r: &Record<'_>) -> AggregateProcessed {
    let mut e = wire05::aggregate_processed_fields(o, r, message(o, false));
    e.wap_suppression_ready = wap::suppression_ready(o, &e);
    check_metadata(o, e.message.as_ref(), e.vote.as_ref(), e.sizes.as_ref());
    e
}

pub(super) fn duty_completed(o: &Object<'_>, r: &Record<'_>) -> DutyCompleted {
    let mut e = events::duty_completed_fields(o, r, |message| message_fields(message, false));
    e.wap_suppression = wap::suppression(o, &e);
    e
}

pub(super) fn aggregate_publication(o: &Object<'_>, r: &Record<'_>) -> AggregatePublication {
    let mut e = wire05::aggregate_publication_fields(o, r, message(o, true), publication_result);
    e.origin_dispatch = point(o, "origin_dispatch", true);
    e.handoff_admission = wire05::admission(o, "handoff_admission", false);

    let default_result = PublicationResult::default();
    let result = e.result.as_ref().unwrap_or(&default_result);
    wire05::check_publication_invocation(o, &e, result);
    let accepted_without_dispatch = result.outcome == "accepted"
        && wire05::missing_is(e.origin_dispatch.as_ref(), &[NOT_REACHED, NOT_EXPOSED]);
    if !accepted_without_dispatch {
        wire05::check_publication_closure(o, &e, result);
    }
    wire05::check_publication_identity(o, &e, result, "message identity");
    wire05::check_publication_summary(o, &e, result);
    check_publication_dispatch(o, &e, result);
    check_metadata(o, e.message.as_ref(), e.vote.as_ref(), e.sizes.as_ref());
    wire05::check_metadata(
        o,
        &e.metadata_status,
        e.vote.as_ref(),
        e.sizes.as_ref(),
        result.outcome == "accepted",
    );
    e
}

fn publication_result(o: &Object<'_>) -> Option<PublicationResult> {
    let p = o.object("result", true)?;
    let mut result = wire05::publication_result_fields(
        &p,
        &[
            "accepted",
            "duplicate_suppressed",
            "cancelled",
            "failed",
            "pending",
            "unknown",
            "suppressed",
        ],
    );
    match result.outcome.as_str() {
        "suppressed" => {
            result.stage = p.enumeration("stage", true, &["network"]);
            result.reason = p.enumeration("reason", true, &["stale"]);
        }
        "failed" => {
            result.stage = p.enumeration("stage", true, &["local", "network"]);
            let mut reasons = wire05::PUBLICATION_FAILURE_REASONS.to_vec();
            if result.stage == "local" {
                reasons.push("no_topic");
            }
            result.reason = p.enumeration("reason", true, &reasons);
        }
        _ => wire05::publication_disposition(&p, &mut result),
    }
    p.done();
    Some(result)
}

fn check_publication_dispatch(o: &Object<'_>, e: &AggregatePublication, result: &PublicationResult) {
    let dispatch = e.origin_dispatch.as_ref();
    if (result.stage == "local" || wire05::missing_is(e.invoked.as_ref(), &[NOT_REACHED]))
        && !wire05::missing_is(dispatch, &[NOT_REACHED])
    {
        o.fail(
            "origin_dispatch",
            format_args!("dispatch was not reached before invocation"),
        );
    }
    if ["suppressed", "duplicate_suppressed"].contains(&result.outcome.as_str())
        && point_time(dispatch).is_some()
    {
        o.fail(
            "origin_dispatch",
            format_args!("a suppressed publication did not dispatch"),
        );
    }
    if let Some(admission) = &e.handoff_admission {
        if e.handoff.is_none() {
            o.fail("handoff", format_args!("required with handoff_admission"));
        }
        if admission.outcome == "rejected"
            && (result.stage != "local" || !["failed", "cancelled"].contains(&result.outcome.as_str()))
        {
            o.fail(
                "handoff_admission",
                format_args!("rejected handoff requires a local failure or cancellation"),
            );
        }
        wire05::check_summary(o, e.closed.as_ref(), &[e.handoff.as_ref(), admission.at.as_ref()]);
    }
    wire05::check_summary(
        o,
        e.closed.as_ref(),
        &[e.handoff.as_ref(), e.invoked.as_ref(), dispatch],
    );
}

fn aggregate_transports(o: &Object<'_>) -> Option<AggregateTransports> {
    let t = o.object("aggregate_transports", true)?;
    let result = AggregateTransports {
        gossipsub: aggregate_transport(&t, "gossipsub"),
        waggle: aggregate_transport(&t, WAGGLE),
    };
    t.done();
    Some(result)
}

fn aggregate_transport(o: &Object<'_>, key: &str) -> Option<AggregateTransport> {
    let t = o.object(key, false)?;
    let (reconstruction, piece_progress, dissemination_policy) = if key == WAGGLE {
        (
            reconstruction(&t),
            piece_progress_hook(&t),
            dissemination_policy(&t),
        )
    } else {
        (None, None, None)
    };
    let result = AggregateTransport {
        identity_rule: if key == WAGGLE {
            t.enumeration("identity_rule", true, &[WOOF_RULE])
        } else {
            t.string("identity_rule", true)
        },
        receipt: events::receipt_hook(&t),
        incomplete_receive: incomplete_receive_hook(&t),
        publish: publish_hook(&t),
        reconstruction,
        piece_progress,
        dissemination_policy,
    };
    t.done();
    Some(result)
}

fn incomplete_receive_hook(o: &Object<'_>) -> Option<IncompleteReceiveHook> {
    let h = o.object("incomplete_receive", true)?;
    let hook = IncompleteReceiveHook {
        coverage: h.enumeration("coverage", true, &["observed", NOT_EXPOSED, "not_applicable"]),
        code_location: h.string("code_location", true),
    };
    h.done();
    Some(hook)
}

fn publish_hook(o: &Object<'_>) -> Option<PublishHook> {
    let h = o.object("publish", true)?;
    let hook = PublishHook {
        code_location: h.string("code_location", true),
        acceptance: h.enumeration(
            "acceptance",
            true,
            &["origin_admission", "peer_queue", "unknown", "not_applicable"],
        ),
        origin_dispatch: h.string("origin_dispatch", true),
    };
    h.done();
    Some(hook)
}

fn reconstruction(o: &Object<'_>) -> Option<ReconstructionHook> {
    let h = o.object("reconstruction", true)?;
    let hook = ReconstructionHook {
        coverage: h.enumeration("coverage", true, &["observed", NOT_EXPOSED]),
        code_location: h.string("code_location", true),
        condition: h.string("condition", true),
    };
    h.done();
    Some(hook)
}

fn piece_progress_hook(o: &Object<'_>) -> Option<PieceProgressHook> {
    let h = o.object("piece_progress", true)?;
    let coverage = h.enumeration("coverage", true, &["observed", NOT_EXPOSED, "disabled"]);
    let hook = PieceProgressHook {
        format: if coverage == "observed" {
            h.enumeration("format", true, &[PIECE_FORMAT])
        } else {
            String::new()
        },
        coverage,
        code_location: h.string("code_location", true),
        sampling_policy: h.string("sampling_policy", true),
    };
    h.done();
    Some(hook)
}

fn dissemination_policy(o: &Object<'_>) -> Option<DisseminationPolicy> {
    let p = o.object("dissemination_policy", true)?;
    let (push_phase_ms, push_phase_ms_missing) = duration_ms(&p, "push_phase_ms");
    let (request_delay_ms, request_delay_ms_missing) = duration_ms(&p, "request_delay_ms");
    p.done();
    Some(DisseminationPolicy {
        push_phase_ms,
        push_phase_ms_missing,
        request_delay_ms,
        request_delay_ms_missing,
    })
}

fn duration_ms(o: &Object<'_>, key: &str) -> (Option<UInt32Value>, String) {
    let Some(v) = o.value(key, true) else {
        return (None, String::new());
    };
    if matches!(variant(Some(v)), Some(Value::KvlistValue(_))) {
        let m = o.decoder().object_value(o.path(key), Some(v));
        let missing = m.enumeration(MISSING_KEY, true, &[NOT_EXPOSED, "not_applicable"]);
        m.done();
        (None, missing)
    } else {
        (
            uint32(o.decoder(), &o.path(key), v).map(|value| UInt32Value { value }),
            String::new(),
        )
    }
}

pub(super) fn uint32(
    d: &Decoder,
    path: &str,
    value: &opentelemetry_proto::tonic::common::v1::AnyValue,
) -> Option<u32> {
    let Some(Value::IntValue(integer)) = variant(Some(value)) else {
        d.fail(path, format_args!("want an OTLP integer"));
        return None;
    };
    u32::try_from(*integer)
        .map_err(|_| d.fail(path, format_args!("integer outside uint32 range")))
        .ok()
}

fn receive_point(o: &Object<'_>, key: &str, allowed_missing: &[&str]) -> Option<Point> {
    let p = point(o, key, true);
    let missing = point_missing(p.as_ref());
    if !missing.is_empty() && !allowed_missing.contains(&missing) {
        o.fail(key, format_args!("unexpected missing value {missing:?}"));
    }
    p
}

fn waggle_progress(o: &Object<'_>) -> Option<WaggleProgress> {
    let p = o.object("waggle_progress", false)?;
    let (offsets, _) = p.list("piece_offsets_us", true);
    if offsets.len() != PIECE_COUNT {
        p.fail(
            "piece_offsets_us",
            format_args!("must contain exactly {PIECE_COUNT} offsets"),
        );
        return None;
    }
    let piece_offsets_us = offsets
        .iter()
        .enumerate()
        .filter_map(|(i, v)| uint32(p.decoder(), &format!("{}.{i}", p.path("piece_offsets_us")), v))
        .collect();
    let result = WaggleProgress {
        format: p.enumeration("format", true, &[PIECE_FORMAT]),
        header_ready: receive_point(&p, "header_ready", &[NOT_REACHED, NOT_EXPOSED]),
        first_valid_piece: receive_point(&p, "first_valid_piece", &[NOT_REACHED]),
        piece_offsets_us,
    };
    p.done();
    Some(result)
}

pub(super) fn aggregate_received(o: &Object<'_>, r: &Record<'_>) -> AggregateReceived {
    let mut e = events::aggregate_received_fields(o, r, message(o, false));
    check_occurrence(o, r, "received", e.received.as_ref());
    if is_waggle(e.message.as_ref()) {
        e.tracking = reference(o, "tracking", true);
        e.reconstruction_ready = receive_point(o, "reconstruction_ready", &[NOT_EXPOSED]);
        e.waggle_progress = waggle_progress(o);
        if e.tracking.is_some() && e.tracking == e.attempt {
            o.fail(
                "tracking",
                format_args!("tracker and complete receipt identities must differ"),
            );
        }
        let receive = Receive {
            tracking: e.tracking.as_ref(),
            occurrence: e.received.as_ref(),
            ready: e.reconstruction_ready.as_ref(),
            progress: e.waggle_progress.as_ref(),
            reached: true,
        };
        check_readiness(o, &receive);
        e.wap_requests = wap::requests(o, &receive);
        e.wap_acceleration = wap::acceleration(o, &receive, e.wap_requests.as_ref());
    }
    e
}

pub(super) fn aggregate_receive_incomplete(o: &Object<'_>, r: &Record<'_>) -> AggregateReceiveIncomplete {
    let outcome = o.enumeration("outcome", true, &["failed", "expired", "cancelled"]);
    let reasons: &[&str] = match outcome.as_str() {
        "failed" => &["assembly_error", "invalid", "other"],
        "expired" => &["evicted", "timeout", "other"],
        _ => &["cancelled"],
    };
    let mut e = AggregateReceiveIncomplete {
        envelope: Some(r.envelope.clone()),
        message: message(o, false),
        tracking: reference(o, "tracking", true),
        terminal: time_of(o, "terminal", true),
        reason: o.enumeration("reason", true, reasons),
        outcome,
        ..Default::default()
    };
    check_occurrence(o, r, "terminal", e.terminal.as_ref());
    if e.tracking
        .as_ref()
        .is_some_and(|x| x.process_id != r.envelope.process_id)
        || e.terminal
            .as_ref()
            .is_some_and(|x| x.process_id != r.envelope.process_id)
    {
        o.fail(
            "tracking",
            format_args!("incomplete receive must close in the emitting tracker process"),
        );
    }
    if is_waggle(e.message.as_ref()) {
        let assembly_error = e.reason == "assembly_error";
        let allowed_missing: &[&str] = if assembly_error {
            &[NOT_EXPOSED]
        } else {
            &[NOT_REACHED, NOT_EXPOSED]
        };
        e.reconstruction_ready = receive_point(o, "reconstruction_ready", allowed_missing);
        e.waggle_progress = waggle_progress(o);
        let receive = Receive {
            tracking: e.tracking.as_ref(),
            occurrence: e.terminal.as_ref(),
            ready: e.reconstruction_ready.as_ref(),
            progress: e.waggle_progress.as_ref(),
            reached: assembly_error,
        };
        check_readiness(o, &receive);
        e.wap_requests = wap::requests(o, &receive);
        e.wap_acceleration = wap::acceleration(o, &receive, e.wap_requests.as_ref());
    }
    e
}

pub(super) fn is_waggle(message: Option<&Message>) -> bool {
    message.is_some_and(|m| m.transport == WAGGLE)
}

fn check_occurrence(o: &Object<'_>, r: &Record<'_>, key: &str, at: Option<&Time>) {
    if at.is_some_and(|at| val(at.unix_ns.as_ref()) != r.time_ns as u64) {
        o.fail(
            key,
            format_args!("source event time must equal the receive occurrence"),
        );
    }
}

pub(super) struct Receive<'a> {
    pub(super) tracking: Option<&'a Ref>,
    pub(super) occurrence: Option<&'a Time>,
    pub(super) ready: Option<&'a Point>,
    pub(super) progress: Option<&'a WaggleProgress>,
    reached: bool,
}

fn check_readiness(o: &Object<'_>, receive: &Receive<'_>) {
    let Some(tracker) = receive.tracking else { return };
    let end = receive
        .occurrence
        .filter(|time| time.process_id == tracker.process_id);
    let ready = point_time(receive.ready);
    if let Some(ready) = ready
        && (ready.process_id != tracker.process_id || end.is_some_and(|end| mono(ready) > mono(end)))
    {
        o.fail(
            "reconstruction_ready",
            format_args!("must be timed on the tracker clock by receive closure"),
        );
    }

    if let Some(progress) = receive.progress {
        check_progress(o, receive, progress);
    }
}

pub(super) fn mono(t: &Time) -> u64 {
    val(t.mono_ns.as_ref())
}

fn check_progress(o: &Object<'_>, receive: &Receive<'_>, progress: &WaggleProgress) {
    let Some(tracker) = receive.tracking else { return };
    let end = receive
        .occurrence
        .filter(|time| time.process_id == tracker.process_id);
    let ready = point_time(receive.ready);
    let header = point_time(progress.header_ready.as_ref());
    let first = point_time(progress.first_valid_piece.as_ref());
    let mut offsets = progress
        .piece_offsets_us
        .iter()
        .copied()
        .filter(|&offset| offset != u32::MAX);
    let max = offsets.clone().max();
    let all_retained = offsets.clone().count() == PIECE_COUNT;

    if first.is_some() != max.is_some()
        || (max.is_some() && !offsets.any(|offset| offset == 0))
        || (max.is_some() && point_missing(progress.header_ready.as_ref()) == NOT_REACHED)
        || ((receive.reached || ready.is_some()) && !all_retained)
        || (point_missing(receive.ready) == NOT_REACHED && all_retained)
    {
        o.fail(
            "waggle_progress",
            format_args!("piece vector disagrees with retention or readiness evidence"),
        );
    }

    let points: Vec<_> = [header, first, ready, end].into_iter().flatten().collect();
    if points.iter().any(|t| t.process_id != tracker.process_id)
        || points.windows(2).any(|pair| mono(pair[0]) > mono(pair[1]))
    {
        o.fail(
            "waggle_progress",
            format_args!("points must be ordered on the tracker clock"),
        );
    }

    if let (Some(max), Some(first)) = (max, first) {
        let elapsed_us = |point: &Time| mono(point).checked_sub(mono(first)).map(|ns| ns / 1_000);
        let max = u64::from(max);
        if ready.is_some_and(|point| elapsed_us(point) != Some(max))
            || (ready.is_none() && end.is_some_and(|point| elapsed_us(point).is_none_or(|us| us < max)))
        {
            o.fail(
                "waggle_progress.piece_offsets_us",
                format_args!("final retention disagrees with readiness or closure"),
            );
        }
    }
}

fn check_metadata(o: &Object<'_>, m: Option<&Message>, vote: Option<&Vote>, sizes: Option<&Sizes>) {
    let (Some(m), Some(vote), Some(sizes)) = (m.filter(|m| m.transport == WAGGLE), vote, sizes) else {
        return;
    };
    if m.slot
        .as_ref()
        .zip(vote.slot.as_ref())
        .is_some_and(|(id, decoded)| id != decoded)
    {
        o.fail("vote.slot", format_args!("does not match the WOOF object slot"));
    }
    if sizes.ssz_bytes.is_some() || sizes.compressed_payload_bytes.is_some() {
        o.fail(
            "sizes",
            format_args!("whole GossipSub SSZ and compressed payload sizes must be not_exposed for Waggle"),
        );
    }
}

pub(super) fn check_attributes(d: &Decoder, r: &Record<'_>, data: &Data) {
    let mut error = None;
    for attribute in &r.attributes {
        if attribute.key == ERROR_TYPE_ATTRIBUTE {
            error = Some(d.string_value(ERROR_TYPE_ATTRIBUTE, attribute.value.as_ref()));
        } else if attribute.key.starts_with("eth.cl.") {
            d.fail(&attribute.key, format_args!("CL attribute on a PQ record"));
        }
    }
    if error.as_deref() != error_type(data) {
        d.fail(
            ERROR_TYPE_ATTRIBUTE,
            format_args!("does not match the outcome or reason"),
        );
    }
}

fn error_type(data: &Data) -> Option<&str> {
    match data {
        Data::OtelPqAggregateReceiveIncomplete(e) if ["failed", "expired"].contains(&e.outcome.as_str()) => {
            Some(&e.reason)
        }
        Data::OtelPqAggregatePublication(e) => e
            .result
            .as_ref()
            .filter(|r| r.outcome == "failed")
            .map(|r| r.reason.as_str()),
        Data::OtelPqAggregateProcessed(e) if e.pool_outcome == "error" => {
            Some(failure_reason(&e.pool_reason, &e.pool_outcome))
        }
        Data::OtelPqAggregateProcessed(e)
            if ["rejected", "error", "dropped"].contains(&e.outcome.as_str()) =>
        {
            Some(failure_reason(&e.reason, &e.outcome))
        }
        Data::OtelPqAggregateProcessed(e) => e
            .admission
            .as_ref()
            .filter(|a| a.outcome == "rejected")
            .map(|a| a.reason.as_str()),
        Data::OtelPqValidationBatch(e) if e.outcome == "failed" => Some(&e.outcome),
        Data::OtelPqOperationCompleted(e) if ["failed", "expired"].contains(&e.outcome.as_str()) => {
            Some(failure_reason(&e.reason, &e.outcome))
        }
        Data::OtelPqDutyCompleted(e)
            if ["failed", "unavailable", "missed_deadline"].contains(&e.outcome.as_str()) =>
        {
            Some(failure_reason(&e.reason, &e.outcome))
        }
        _ => None,
    }
}

fn failure_reason<'a>(reason: &'a str, outcome: &'a str) -> &'a str {
    if reason.is_empty() || reason == "none" {
        outcome
    } else {
        reason
    }
}
