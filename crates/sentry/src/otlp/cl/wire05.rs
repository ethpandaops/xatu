use std::collections::HashSet;

use xatu_proto::xatu::telemetry::cl::{
    Admission, Closed, ObjectProcessed, ObjectPublication, Point, PublicationResult, TrafficContext,
    TrafficDescriptor,
};

use super::bandwidth::{rpc_io, stream_io};
use super::events::{
    ACCEPTED, BEACON_BLOCK, CANCELLED, ERROR_OUTCOME, MISSING_KEY, NOT_APPLICABLE, NOT_DECODED, NOT_EXPOSED,
    OBJECT_KINDS, POINT_MISSING, REASON_NONE, ROLES, TRAFFIC_CATEGORIES, UNKNOWN, local_id, local_process,
    message, object, object_missing, occurred_at, ordered, point, point_missing, point_time,
    publication_origin, require_reason, time_of,
};
use super::{error_type, events, votes};
use crate::otlp::{decode::Object, record::Record};

const NOT_REACHED: &str = "not_reached";
const RESOLVED: &str = "resolved";
pub(super) const REJECTED: &str = "rejected";
const FAILED: &str = "failed";
const DECODE_ERR: &str = "decode_error";

const OPEN_OUTCOMES: &[&str] = &[UNKNOWN, "pending"];
const UNRESOLVED_OUTCOMES: &[&str] = &[UNKNOWN, "pending", NOT_REACHED];
pub(super) const PROCESS_FAILED: &[&str] = &[REJECTED, DECODE_ERR, ERROR_OUTCOME, "dropped"];

fn observed_point(o: &Object<'_>, r: &Record<'_>, key: &str) -> Option<Point> {
    let p = point(o, r, key);
    let m = point_missing(p.as_ref());
    if !m.is_empty() && m != NOT_EXPOSED {
        o.fail(key, format_args!("want a time or not_exposed, got {m}"));
    }
    p
}

fn closed_at(o: &Object<'_>, r: &Record<'_>) -> Option<Closed> {
    let c = o.object("closed", true)?;
    let result = Closed {
        at: time_of(&c, r, "at"),
        cause: c.enumeration("cause", true, &[RESOLVED, "expired", "interrupted"]),
    };
    c.done();
    occurred_at(o, r, result.at.as_ref());
    Some(result)
}

fn admission(o: &Object<'_>, r: &Record<'_>) -> Option<Admission> {
    let a = o.object("admission", true)?;
    let mut result = Admission {
        outcome: a.enumeration(
            "outcome",
            true,
            &[
                ACCEPTED,
                REJECTED,
                UNKNOWN,
                "pending",
                NOT_REACHED,
                NOT_APPLICABLE,
            ],
        ),
        ..Default::default()
    };
    match result.outcome.as_str() {
        ACCEPTED => result.at = observed_point(&a, r, "at"),
        REJECTED => {
            result.at = observed_point(&a, r, "at");
            result.reason = a.enumeration("reason", true, &["queue_full", "shutdown", "other"]);
        }
        _ => {}
    }
    a.done();
    Some(result)
}

fn publication_result(o: &Object<'_>, r: &Record<'_>) -> Option<PublicationResult> {
    let p = o.object("result", true)?;
    let mut result = PublicationResult {
        outcome: p.enumeration(
            "outcome",
            true,
            &[
                ACCEPTED,
                "duplicate_suppressed",
                CANCELLED,
                FAILED,
                "pending",
                UNKNOWN,
            ],
        ),
        ..Default::default()
    };
    if result.outcome.is_empty() || OPEN_OUTCOMES.contains(&result.outcome.as_str()) {
        p.done();
        return Some(result);
    }
    result.at = observed_point(&p, r, "at");
    match result.outcome.as_str() {
        ACCEPTED => {
            result.stage = p.enumeration("stage", true, &["network"]);
            result.reason = p.enumeration("reason", false, &[REASON_NONE, "accepted_zero_recipients"]);
        }
        "duplicate_suppressed" => {
            result.stage = p.enumeration("stage", true, &["local", "network"]);
            result.reason = p.enumeration("reason", true, &["duplicate"]);
        }
        CANCELLED => {
            result.stage = p.enumeration("stage", true, &["local", "network"]);
            result.reason = p.enumeration("reason", true, &[CANCELLED]);
        }
        FAILED => {
            result.stage = p.enumeration("stage", true, &["local", "network"]);
            result.reason = p.enumeration(
                "reason",
                true,
                &[
                    "queue_full",
                    "encode_error",
                    "no_peers",
                    "invalid",
                    "timeout",
                    "other",
                    "shutdown",
                ],
            );
        }
        _ => {}
    }
    p.done();
    Some(result)
}

pub(super) fn object_publication(o: &Object<'_>, r: &Record<'_>) -> (ObjectPublication, String) {
    let mut p = ObjectPublication {
        envelope: Some(r.envelope.clone()),
        publication_id: local_id(o, r, "publication"),
        object_kind: o.enumeration("object_kind", true, votes::object_kinds(r)),
        role: o.enumeration("role", true, ROLES),
        handoff: observed_point(o, r, "handoff"),
        invoked: point(o, r, "invoked"),
        result: publication_result(o, r),
        closed: closed_at(o, r),
        ..Default::default()
    };
    if votes::is_vote(&p.object_kind) {
        p.message = message(o);
        p.object = votes::object(o, &p.object_kind, p.message.as_ref(), false);
        if p.object_kind == votes::ATTESTATION {
            p.attestation_subnet = votes::attestation_subnet(o);
        }
    } else {
        p.object = object(o, &p.object_kind);
        p.message = message(o);
    }
    (p.origin_basis, p.origin_reference) = publication_origin(o, p.object.as_ref(), &p.role);

    let default_result = PublicationResult::default();
    let result = p.result.as_ref().unwrap_or(&default_result);
    match result.stage.as_str() {
        "local" => {
            if point_missing(p.invoked.as_ref()) != NOT_REACHED {
                o.fail(
                    "invoked",
                    format_args!("a local result is decided before invocation"),
                );
            }
        }
        "network" => {
            let m = point_missing(p.invoked.as_ref());
            if !m.is_empty() && m != NOT_EXPOSED {
                o.fail(
                    "invoked",
                    format_args!("a network result has an invocation time or not_exposed"),
                );
            }
        }
        _ => {}
    }
    let cause = p.closed.as_ref().map_or("", |c| c.cause.as_str());
    if !cause.is_empty() && !result.outcome.is_empty() && result.stage.is_empty() == (cause == RESOLVED) {
        o.fail(
            "closed.cause",
            format_args!("resolved exactly when the result is known"),
        );
    }
    ordered(
        o,
        p.closed.as_ref().and_then(|c| c.at.as_ref()),
        &[
            p.handoff.as_ref().and_then(|h| h.time.as_ref()),
            point_time(p.invoked.as_ref()),
            point_time(result.at.as_ref()),
        ],
    );
    let t = error_type(&result.outcome, &result.reason, &[FAILED]);
    (p, t)
}

pub(super) fn object_processed(o: &Object<'_>, r: &Record<'_>) -> ObjectProcessed {
    let outcomes: Vec<&str> = [ACCEPTED, "ignored", "deferred", CANCELLED]
        .into_iter()
        .chain(PROCESS_FAILED.iter().copied())
        .chain(UNRESOLVED_OUTCOMES.iter().copied())
        .collect();
    let mut p = ObjectProcessed {
        envelope: Some(r.envelope.clone()),
        attempt_id: local_id(o, r, "attempt"),
        object_kind: o.enumeration("object_kind", true, OBJECT_KINDS),
        submitted: point(o, r, "submitted"),
        admission: admission(o, r),
        decode_started: point(o, r, "decode_started"),
        decode_finished: point(o, r, "decode_finished"),
        validation_started: point(o, r, "validation_started"),
        validation_finished: point(o, r, "validation_finished"),
        outcome: o.enumeration("outcome", true, &outcomes),
        reason: o.enumeration(
            "reason",
            true,
            &[
                REASON_NONE,
                "duplicate",
                "unknown_parent",
                "invalid",
                "queue_full",
                DECODE_ERR,
                "timeout",
                CANCELLED,
                "other",
            ],
        ),
        closed: closed_at(o, r),
        ..Default::default()
    };
    (p.receipt_id, p.receipt_missing) = receipt_ref(o, r);
    p.object = object(o, &p.object_kind);
    p.message = message(o);

    if let Some(gaps) = o.object("readiness_gaps", false) {
        p.import_gap = gaps.enumeration("import", false, POINT_MISSING);
        p.data_availability_gap = gaps.enumeration("data_availability", false, POINT_MISSING);
        p.execution_gap = gaps.enumeration("execution", false, POINT_MISSING);
        if gaps.keys().is_empty() {
            gaps.decoder()
                .fail(&o.path("readiness_gaps"), format_args!("needs at least one gap"));
        }
        gaps.done();
        let applicable = |gap: &str| !gap.is_empty() && gap != NOT_APPLICABLE;
        if p.object_kind == BEACON_BLOCK
            && (applicable(&p.data_availability_gap) || applicable(&p.execution_gap))
        {
            gaps.decoder().fail(
                &o.path("readiness_gaps"),
                format_args!("data availability and execution are not applicable to blocks"),
            );
        }
    }

    check_processed(o, &p);

    let closed = p.closed.as_ref().and_then(|c| c.at.as_ref());
    let validation_started = point_time(p.validation_started.as_ref());
    let validation_finished = point_time(p.validation_finished.as_ref());
    let admission_at = p.admission.as_ref().and_then(|a| point_time(a.at.as_ref()));
    ordered(
        o,
        closed,
        &[
            point_time(p.submitted.as_ref()),
            admission_at,
            validation_started,
            validation_finished,
        ],
    );
    let decode_started = point_time(p.decode_started.as_ref());
    let decode_finished = point_time(p.decode_finished.as_ref());
    if p.outcome == DECODE_ERR {
        ordered(
            o,
            closed,
            &[
                validation_started,
                decode_started,
                decode_finished,
                validation_finished,
            ],
        );
    } else {
        ordered(o, closed, &[decode_started, decode_finished, validation_finished]);
    }
    p
}

fn receipt_ref(o: &Object<'_>, r: &Record<'_>) -> (String, String) {
    let Some(reference) = o.object("receipt", true) else {
        return (String::new(), String::new());
    };
    let mut id = String::new();
    let mut missing = String::new();
    if reference.has(MISSING_KEY) {
        missing = reference.enumeration(MISSING_KEY, true, &[NOT_EXPOSED]);
    } else {
        local_process(&reference, r);
        id = reference.string("id", true);
    }
    reference.done();
    (id, missing)
}

fn check_processed(o: &Object<'_>, p: &ObjectProcessed) {
    let outcome = p.outcome.as_str();
    let admitted = p.admission.as_ref().map_or("", |a| a.outcome.as_str());
    let timed = |pt: Option<&Point>| point_time(pt).is_some() || point_missing(pt) == NOT_EXPOSED;

    if outcome == ACCEPTED {
        if !object_missing(p.object.as_ref()).is_empty() {
            o.fail("object", format_args!("an accepted object must be decoded"));
        }
        if !timed(p.validation_started.as_ref()) || !timed(p.validation_finished.as_ref()) {
            o.fail(
                "outcome",
                format_args!("an accepted attempt has validation times or not_exposed"),
            );
        }
        require_reason(o, &p.reason, &[REASON_NONE]);
    } else if outcome == DECODE_ERR {
        check_decode_failure(o, p);
    } else if UNRESOLVED_OUTCOMES.contains(&outcome) {
        if point_time(p.validation_finished.as_ref()).is_some() {
            o.fail(
                "validation_finished",
                format_args!("an unresolved decision has no finish time"),
            );
        }
        require_reason(o, &p.reason, &[REASON_NONE]);
    }

    if (PROCESS_FAILED.contains(&outcome) || outcome == CANCELLED) && p.reason == REASON_NONE {
        o.fail("reason", format_args!("a failed attempt needs a reason"));
    }

    check_admission(o, p);

    let cause = p.closed.as_ref().map_or("", |c| c.cause.as_str());
    if !cause.is_empty() && !outcome.is_empty() && OPEN_OUTCOMES.contains(&outcome) == (cause == RESOLVED) {
        o.fail(
            "closed.cause",
            format_args!("resolved exactly when the decision is known"),
        );
    }

    let executed = outcome == ACCEPTED
        || point_time(p.validation_started.as_ref()).is_some()
        || point_time(p.validation_finished.as_ref()).is_some();
    if executed && ![ACCEPTED, UNKNOWN, NOT_APPLICABLE].contains(&admitted) {
        o.fail("admission", format_args!("executed work was admitted"));
    }
}

fn check_decode_failure(o: &Object<'_>, p: &ObjectProcessed) {
    if object_missing(p.object.as_ref()) != NOT_DECODED {
        o.fail("object", format_args!("a decode failure has no decoded object"));
    }
    let (started, finished) = (p.validation_started.as_ref(), p.validation_finished.as_ref());
    match point_missing(started) {
        NOT_REACHED => {
            if point_missing(finished) != NOT_REACHED {
                o.fail(
                    "validation_finished",
                    format_args!("validation finished without starting"),
                );
            }
        }
        NOT_APPLICABLE => o.fail(
            "validation_started",
            format_args!("use not_reached if validation did not start"),
        ),
        _ => {
            if point_time(finished).is_none() && point_missing(finished) != NOT_EXPOSED {
                o.fail(
                    "validation_finished",
                    format_args!("a decode failure must preserve the started validation operation"),
                );
            }
        }
    }
}

fn check_admission(o: &Object<'_>, p: &ObjectProcessed) {
    let admitted = p.admission.as_ref().map_or("", |a| a.outcome.as_str());
    let submitted = p.submitted.as_ref();

    if (admitted == ACCEPTED || admitted == REJECTED)
        && point_time(submitted).is_none()
        && point_missing(submitted) != NOT_EXPOSED
    {
        o.fail(
            "submitted",
            format_args!("an admission decision has a submission time or not_exposed"),
        );
    }
    if point_missing(submitted) == NOT_REACHED && admitted != NOT_REACHED {
        o.fail(
            "admission",
            format_args!("an unreached submission has no admission"),
        );
    }
    let cause = p.closed.as_ref().map_or("", |c| c.cause.as_str());
    if admitted == REJECTED
        && (p.outcome != NOT_REACHED
            || cause != RESOLVED
            || point_missing(p.validation_started.as_ref()) != NOT_REACHED
            || point_missing(p.validation_finished.as_ref()) != NOT_REACHED)
    {
        o.fail(
            "admission",
            format_args!("a refused submission resolves without reaching validation"),
        );
    }
}

pub(super) fn traffic_context(o: &Object<'_>, r: &Record<'_>) -> (TrafficContext, String) {
    let (mut c, error_type) = events::traffic_context(o, r);
    check_descriptors(o, &c.descriptors);
    c.stream_io = stream_io(o);
    c.rpc_io = rpc_io(o);
    (c, error_type)
}

fn check_descriptors(o: &Object<'_>, descriptors: &[TrafficDescriptor]) {
    let mut complete = HashSet::new();
    let mut partials = HashSet::new();
    for d in descriptors {
        if d.representation == "complete_payload" {
            complete.insert(d.category.as_str());
            if d.encoding != "snappy" && d.encoding != "uncompressed" {
                o.fail(
                    "descriptors",
                    format_args!("a complete payload is snappy or uncompressed"),
                );
            }
            continue;
        }
        partials.insert(d.representation.as_str());
        if d.category != "data_availability" || d.encoding != "opaque" {
            o.fail(
                "descriptors",
                format_args!("only opaque data availability is partial"),
            );
        }
    }
    if complete.len() != TRAFFIC_CATEGORIES.len() {
        o.fail(
            "descriptors",
            format_args!("every category has a complete payload descriptor"),
        );
    }
    if partials.len() == 1 {
        o.fail(
            "descriptors",
            format_args!("partial body and metadata are declared together"),
        );
    }
}
