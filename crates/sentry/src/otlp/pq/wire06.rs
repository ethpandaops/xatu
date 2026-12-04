use opentelemetry_proto::tonic::common::v1::any_value::Value;
use xatu_proto::{
    pbjson_types::UInt32Value,
    xatu::{
        decorated_event::Data,
        telemetry::pq::{
            AggregateReceiveIncomplete, AggregateReceived, AggregateTransport, AggregateTransports,
            DisseminationPolicy, IncompleteReceiveHook, Message, PieceProgressHook, Point, PublishHook,
            ReconstructionHook, Ref, Sizes, Time, Vote, WaggleProgress,
        },
    },
};

use super::{
    events::receipt_hook,
    types::{MISSING_KEY, NOT_EXPOSED, message, point, point_missing, point_time, reference, time_of, val},
};
use crate::otlp::{
    decode::{Decoder, Object, variant},
    record::Record,
};

const WAGGLE: &str = "waggle";
const WOOF_RULE: &str = "woof-aggregate-id-v1";
const PIECE_FORMAT: &str = "woof_all_64_v1";
const PIECE_COUNT: usize = 64;
const NOT_REACHED: &str = "not_reached";

pub(super) fn aggregate_transports(o: &Object<'_>) -> Option<AggregateTransports> {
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
        receipt: receipt_hook(&t),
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

fn uint32(d: &Decoder, path: &str, value: &opentelemetry_proto::tonic::common::v1::AnyValue) -> Option<u32> {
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

pub(super) fn complete_receive(o: &Object<'_>, r: &Record<'_>, e: &mut AggregateReceived) {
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
        check_readiness(
            o,
            &Receive {
                tracking: e.tracking.as_ref(),
                occurrence: e.received.as_ref(),
                ready: e.reconstruction_ready.as_ref(),
                progress: e.waggle_progress.as_ref(),
                reached: true,
            },
        );
    }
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
        message: message(o, "message", false, r),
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
        check_readiness(
            o,
            &Receive {
                tracking: e.tracking.as_ref(),
                occurrence: e.terminal.as_ref(),
                ready: e.reconstruction_ready.as_ref(),
                progress: e.waggle_progress.as_ref(),
                reached: assembly_error,
            },
        );
    }
    e
}

fn is_waggle(message: Option<&Message>) -> bool {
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

struct Receive<'a> {
    tracking: Option<&'a Ref>,
    occurrence: Option<&'a Time>,
    ready: Option<&'a Point>,
    progress: Option<&'a WaggleProgress>,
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

fn mono(t: &Time) -> u64 {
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

pub(super) fn check_metadata(
    o: &Object<'_>,
    m: Option<&Message>,
    vote: Option<&Vote>,
    sizes: Option<&Sizes>,
) {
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
        if attribute.key == "error.type" {
            error = Some(d.string_value("error.type", attribute.value.as_ref()));
        } else if attribute.key.starts_with("eth.cl.") {
            d.fail(&attribute.key, format_args!("CL attribute on a PQ record"));
        }
    }
    if error.as_deref() != error_type(data) {
        d.fail("error.type", format_args!("does not match the outcome or reason"));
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
