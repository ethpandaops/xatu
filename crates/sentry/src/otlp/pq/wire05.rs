use std::collections::HashMap;

use xatu_proto::{
    pbjson_types::UInt64Value,
    xatu::telemetry::pq::{
        Admission, AggregateProcessed, AggregatePublication, AggregationBits, Closed, OperationCompleted,
        Point, PublicationResult, Ref, Sizes, Vote, Workload,
    },
};

use super::types::{
    MISSING_KEY, NOT_EXPOSED, REASONS, VERIFY_SCOPES, message, metadata, point, point_missing, point_time,
    ref_fields, reference, time_of, val,
};
use super::wire06;
use crate::otlp::{
    decode::{Object, quote},
    record::{Record, SCHEMA_VERSION_06},
};

const NOT_REACHED: &str = "not_reached";
const NOT_APPLICABLE: &str = "not_applicable";
const ACCEPTED: &str = "accepted";
const REJECTED: &str = "rejected";
const DECODED: &str = "decoded";
const RESOLVED: &str = "resolved";
const PENDING: &str = "pending";
const UNKNOWN: &str = "unknown";
const INSERTED: &str = "inserted";
const ALREADY_AVAILABLE: &str = "already_available";
const NOT_INSERTED: &str = "not_inserted";
const DECODE_ERROR: &str = "decode_error";
const ERROR_OUTCOME: &str = "error";
const COMMITTEE_KIND: &str = "committee";

const UNRESOLVED_OUTCOMES: &[&str] = &[UNKNOWN, PENDING, NOT_REACHED];
const OPEN_OUTCOMES: &[&str] = &[UNKNOWN, PENDING];
const POOL_ELIGIBLE: &[&str] = &[INSERTED, ALREADY_AVAILABLE, ERROR_OUTCOME, PENDING];

fn observed_point(o: &Object<'_>, key: &str, required: bool) -> Option<Point> {
    let p = point(o, key, required);
    let m = point_missing(p.as_ref());
    if !m.is_empty() && m != NOT_EXPOSED {
        o.fail(key, format_args!("want a time or not_exposed, got {m}"));
    }
    p
}

fn closed_at(o: &Object<'_>, r: &Record<'_>) -> Option<Closed> {
    let c = o.object("closed", true)?;
    let result = Closed {
        at: time_of(&c, "at", true),
        cause: c.enumeration("cause", true, &[RESOLVED, "expired", "interrupted"]),
    };
    c.done();
    if let Some(at) = &result.at {
        if at.process_id != r.envelope.process_id {
            o.fail(
                "closed.at.process_id",
                format_args!("{} is not the emitting process", quote(&at.process_id)),
            );
        }
        if r.time_ns as u64 != val(at.unix_ns.as_ref()) {
            o.fail(
                "closed.at.unix_ns",
                format_args!("differs from the record time, the occurrence of a summary"),
            );
        }
    }
    Some(result)
}

fn admission(o: &Object<'_>, key: &str, required: bool) -> Option<Admission> {
    let a = o.object(key, required)?;
    let mut result = Admission {
        outcome: a.enumeration(
            "outcome",
            true,
            &[ACCEPTED, REJECTED, UNKNOWN, PENDING, NOT_REACHED, NOT_APPLICABLE],
        ),
        ..Default::default()
    };
    match result.outcome.as_str() {
        ACCEPTED => result.at = observed_point(&a, "at", true),
        REJECTED => {
            result.at = observed_point(&a, "at", true);
            result.reason = a.enumeration("reason", true, &["queue_full", "shutdown", "other"]);
        }
        _ => {}
    }
    a.done();
    Some(result)
}

fn publication_result(o: &Object<'_>, wire06: bool) -> Option<PublicationResult> {
    let p = o.object("result", true)?;
    let mut outcomes = vec![
        ACCEPTED,
        "duplicate_suppressed",
        "cancelled",
        "failed",
        PENDING,
        UNKNOWN,
    ];
    if wire06 {
        outcomes.push("suppressed");
    }
    let mut result = PublicationResult {
        outcome: p.enumeration("outcome", true, &outcomes),
        ..Default::default()
    };
    if OPEN_OUTCOMES.contains(&result.outcome.as_str()) || result.outcome.is_empty() {
        p.done();
        return Some(result);
    }
    result.at = observed_point(&p, "at", true);
    match result.outcome.as_str() {
        ACCEPTED => {
            result.stage = p.enumeration("stage", true, &["network"]);
            result.reason = p.enumeration("reason", false, &["none", "accepted_zero_recipients"]);
        }
        "duplicate_suppressed" => {
            result.stage = p.enumeration("stage", true, &["local", "network"]);
            result.reason = p.enumeration("reason", true, &["duplicate"]);
        }
        "cancelled" => {
            result.stage = p.enumeration("stage", true, &["local", "network"]);
            result.reason = p.enumeration("reason", true, &["cancelled"]);
        }
        "suppressed" => {
            result.stage = p.enumeration("stage", true, &["network"]);
            result.reason = p.enumeration("reason", true, &["stale"]);
        }
        "failed" => {
            result.stage = p.enumeration("stage", true, &["local", "network"]);
            let mut reasons = vec![
                "queue_full",
                "encode_error",
                "no_peers",
                "invalid",
                "timeout",
                "other",
                "shutdown",
            ];
            if wire06 && result.stage == "local" {
                reasons.push("no_topic");
            }
            result.reason = p.enumeration("reason", true, &reasons);
        }
        _ => {}
    }
    p.done();
    Some(result)
}

pub(super) fn aggregate_processed(o: &Object<'_>, r: &Record<'_>) -> AggregateProcessed {
    let mut e = AggregateProcessed {
        envelope: Some(r.envelope.clone()),
        message: message(o, "message", false, r),
        attempt: reference(o, "attempt", true),
        submitted: point(o, "submitted", true),
        admission: admission(o, "admission", true),
        started: point(o, "started", true),
        finished: point(o, "finished", true),
        usable: point(o, "usable", true),
        outcome: o.enumeration(
            "outcome",
            true,
            &[
                ACCEPTED,
                REJECTED,
                "ignored",
                "deferred",
                ERROR_OUTCOME,
                "dropped",
                "cancelled",
                UNKNOWN,
                PENDING,
                NOT_REACHED,
            ],
        ),
        decision_stage: o.enumeration(
            "decision_stage",
            false,
            &["decode", "precheck", "queue", "validation"],
        ),
        pool_outcome: o.enumeration(
            "pool_outcome",
            true,
            &[
                INSERTED,
                ALREADY_AVAILABLE,
                NOT_INSERTED,
                NOT_APPLICABLE,
                ERROR_OUTCOME,
                PENDING,
                UNKNOWN,
            ],
        ),
        reason: o.enumeration("reason", true, REASONS),
        pool_reason: o.enumeration("pool_reason", false, REASONS),
        batch: reference(o, "batch", false),
        proof_verify_ns: o.decimal("proof_verify_ns", false),
        proof_verify_scope: o.enumeration("proof_verify_scope", false, VERIFY_SCOPES),
        closed: closed_at(o, r),
        ..Default::default()
    };
    (e.receipt_attempt, e.receipt_attempt_missing) = receipt_ref(o);
    (e.metadata_status, e.vote, e.sizes) = metadata(o);

    check_processed(o, &e);
    let admission_at = e.admission.as_ref().and_then(|a| a.at.as_ref());
    check_summary(
        o,
        e.closed.as_ref(),
        &[
            e.submitted.as_ref(),
            admission_at,
            e.started.as_ref(),
            e.finished.as_ref(),
        ],
    );
    check_summary(o, e.closed.as_ref(), &[e.usable.as_ref()]);
    let trusted = e.outcome == ACCEPTED || [INSERTED, ALREADY_AVAILABLE].contains(&e.pool_outcome.as_str());
    check_metadata(o, &e.metadata_status, e.vote.as_ref(), e.sizes.as_ref(), trusted);
    if r.envelope.schema_version == SCHEMA_VERSION_06 {
        wire06::check_metadata(o, e.message.as_ref(), e.vote.as_ref(), e.sizes.as_ref());
    }
    e
}

fn receipt_ref(o: &Object<'_>) -> (Option<Ref>, String) {
    let Some(attempt) = o.object("receipt_attempt", true) else {
        return (None, String::new());
    };
    if attempt.has(MISSING_KEY) {
        let missing = attempt.enumeration(MISSING_KEY, true, &[NOT_EXPOSED]);
        attempt.done();
        return (None, missing);
    }
    (Some(ref_fields(&attempt)), String::new())
}

fn missing_is(p: Option<&Point>, allowed: &[&str]) -> bool {
    point_time(p).is_none() && allowed.contains(&point_missing(p))
}

fn check_processed(o: &Object<'_>, e: &AggregateProcessed) {
    check_decision(o, e);
    check_resolution(o, e);
}

fn check_decision(o: &Object<'_>, e: &AggregateProcessed) {
    let (outcome, pool, stage, status) = (
        e.outcome.as_str(),
        e.pool_outcome.as_str(),
        e.decision_stage.as_str(),
        e.metadata_status.as_str(),
    );
    let unresolved = UNRESOLVED_OUTCOMES.contains(&outcome);

    if e.proof_verify_ns.is_some() && e.proof_verify_scope.is_empty() {
        o.fail(
            "proof_verify_scope",
            format_args!("required with proof_verify_ns"),
        );
    }
    if (outcome == ACCEPTED || pool == INSERTED || pool == ALREADY_AVAILABLE) && status != DECODED {
        o.fail(
            "metadata_status",
            format_args!("an accepted or pool-available aggregate is decoded"),
        );
    }
    match status {
        "malformed" | "not_decoded" => {
            if status == "malformed"
                && (stage != "decode"
                    || e.reason != DECODE_ERROR
                    || (outcome != REJECTED && outcome != ERROR_OUTCOME))
            {
                o.fail(
                    "metadata_status",
                    format_args!("a malformed aggregate ends at decode with decode_error, rejected or error"),
                );
            }
            if !missing_is(e.started.as_ref(), &[NOT_REACHED])
                || !missing_is(e.finished.as_ref(), &[NOT_REACHED])
                || !missing_is(e.usable.as_ref(), &[NOT_REACHED])
            {
                o.fail(
                    "metadata_status",
                    format_args!("an undecoded aggregate has unreached validation and usable points"),
                );
            }
            if stage == "validation" {
                o.fail(
                    "decision_stage",
                    format_args!("an undecoded aggregate has no validation decision"),
                );
            }
            if pool != NOT_INSERTED && pool != NOT_APPLICABLE {
                o.fail(
                    "pool_outcome",
                    format_args!("an undecoded aggregate is not inserted"),
                );
            }
        }
        DECODED if stage == "decode" || e.reason == DECODE_ERROR => {
            o.fail(
                "decision_stage",
                format_args!("a decoded aggregate has no decode failure"),
            );
        }
        _ => {}
    }
    if unresolved != stage.is_empty() {
        o.fail(
            "decision_stage",
            format_args!("present exactly when the outcome is a decision"),
        );
    }
    if unresolved && (point_time(e.finished.as_ref()).is_some() || e.reason != "none") {
        o.fail(
            "outcome",
            format_args!("an unresolved decision has no finish time and reason none"),
        );
    }
}

fn check_usable(o: &Object<'_>, pool: &str, usable: Option<&Point>) {
    let fail = |msg: std::fmt::Arguments<'_>| o.fail("usable", msg);
    match pool {
        INSERTED => {
            if !missing_is(usable, &[NOT_EXPOSED]) && point_time(usable).is_none() {
                fail(format_args!(
                    "an inserted aggregate has a usable time or not_exposed"
                ));
            }
        }
        UNKNOWN => {
            if !missing_is(usable, &[NOT_EXPOSED]) {
                fail(format_args!("an unknown pool outcome has usable not_exposed"));
            }
        }
        PENDING | ERROR_OUTCOME | NOT_INSERTED => {
            if !missing_is(usable, &[NOT_REACHED]) {
                fail(format_args!("must be not_reached for pool outcome {pool}"));
            }
        }
        ALREADY_AVAILABLE => {
            if !missing_is(usable, &[NOT_APPLICABLE]) {
                fail(format_args!(
                    "must be not_applicable for an already available aggregate"
                ));
            }
        }
        NOT_APPLICABLE if !missing_is(usable, &[NOT_APPLICABLE, NOT_REACHED]) => {
            fail(format_args!(
                "must be not_applicable or not_reached without a pool"
            ));
        }
        _ => {}
    }
}

fn check_resolution(o: &Object<'_>, e: &AggregateProcessed) {
    let (outcome, pool, stage) = (
        e.outcome.as_str(),
        e.pool_outcome.as_str(),
        e.decision_stage.as_str(),
    );
    check_usable(o, pool, e.usable.as_ref());

    if !e.pool_reason.is_empty() && ![ERROR_OUTCOME, NOT_INSERTED, ALREADY_AVAILABLE].contains(&pool) {
        o.fail(
            "pool_reason",
            format_args!("only for an error, not_inserted or already_available pool outcome"),
        );
    }
    let admitted = e.admission.as_ref().map_or("", |a| a.outcome.as_str());
    if (admitted == ACCEPTED || admitted == REJECTED)
        && !missing_is(e.submitted.as_ref(), &[NOT_EXPOSED])
        && point_time(e.submitted.as_ref()).is_none()
    {
        o.fail(
            "submitted",
            format_args!("an admission decision has a submission time or not_exposed"),
        );
    }
    let cause = e.closed.as_ref().map_or("", |c| c.cause.as_str());
    if admitted == REJECTED
        && (outcome != NOT_REACHED || cause != RESOLVED || !missing_is(e.started.as_ref(), &[NOT_REACHED]))
    {
        o.fail(
            "admission",
            format_args!("a refused submission resolves without reaching validation"),
        );
    }
    let open = OPEN_OUTCOMES.contains(&outcome) || OPEN_OUTCOMES.contains(&pool);
    if !cause.is_empty() && open == (cause == RESOLVED) {
        o.fail(
            "closed.cause",
            format_args!("resolved exactly when the decision and pool outcome are known"),
        );
    }
    if POOL_ELIGIBLE.contains(&pool) && ![ACCEPTED, "deferred", UNKNOWN].contains(&outcome) {
        o.fail(
            "pool_outcome",
            format_args!("pool work belongs to an accepted or deferred attempt"),
        );
    }
    let executed = outcome == ACCEPTED
        || point_time(e.started.as_ref()).is_some()
        || point_time(e.finished.as_ref()).is_some()
        || stage == "validation"
        || POOL_ELIGIBLE.contains(&pool);
    if executed && ![ACCEPTED, UNKNOWN, NOT_APPLICABLE].contains(&admitted) {
        o.fail("admission", format_args!("executed work was admitted"));
    }
}

pub(super) fn aggregate_publication(o: &Object<'_>, r: &Record<'_>) -> AggregatePublication {
    let wire06 = r.envelope.schema_version == SCHEMA_VERSION_06;
    let mut e = AggregatePublication {
        envelope: Some(r.envelope.clone()),
        message: message(o, "message", true, r),
        publication: reference(o, "publication", true),
        invoked: point(o, "invoked", true),
        operation: reference(o, "operation", false),
        duty: reference(o, "duty", false),
        duty_revision: o.uint("duty_revision", false, 0),
        handoff: observed_point(o, "handoff", false),
        recipient_count: o.uint("recipient_count", false, 0),
        result: publication_result(o, wire06),
        closed: closed_at(o, r),
        ..Default::default()
    };
    (e.metadata_status, e.vote, e.sizes) = metadata(o);
    if wire06 {
        e.origin_dispatch = point(o, "origin_dispatch", true);
        e.handoff_admission = admission(o, "handoff_admission", false);
    }

    let default_result = PublicationResult::default();
    let result = e.result.as_ref().unwrap_or(&default_result);
    match result.stage.as_str() {
        "local" => {
            if !missing_is(e.invoked.as_ref(), &[NOT_REACHED]) {
                o.fail(
                    "invoked",
                    format_args!("a local result is decided before invocation"),
                );
            }
        }
        "network"
            if !missing_is(e.invoked.as_ref(), &[NOT_EXPOSED])
                && point_time(e.invoked.as_ref()).is_none() =>
        {
            o.fail(
                "invoked",
                format_args!("a network result has an invocation time or not_exposed"),
            );
        }
        _ => {}
    }
    if missing_is(e.invoked.as_ref(), &[NOT_REACHED]) && e.handoff.is_none() {
        o.fail("handoff", format_args!("required when the call was not reached"));
    }
    let cause = e.closed.as_ref().map_or("", |c| c.cause.as_str());
    let accepted_without_dispatch = wire06
        && result.outcome == ACCEPTED
        && missing_is(e.origin_dispatch.as_ref(), &[NOT_REACHED, NOT_EXPOSED]);
    if !accepted_without_dispatch
        && !cause.is_empty()
        && !result.outcome.is_empty()
        && result.stage.is_empty() == (cause == RESOLVED)
    {
        o.fail(
            "closed.cause",
            format_args!("resolved exactly when the result is known"),
        );
    }
    let message_missing = e.message.as_ref().map_or("", |m| m.missing.as_str());
    let identity = if wire06 { "message identity" } else { "gossip ID" };
    if result.outcome == ACCEPTED && (!message_missing.is_empty() || e.metadata_status != DECODED) {
        o.fail(
            "result",
            format_args!("an accepted publication has a {identity} and decoded metadata"),
        );
    }
    if !message_missing.is_empty() && result.outcome != "failed" && result.outcome != "cancelled" {
        o.fail(
            "message",
            format_args!("only a failed or cancelled publication lacks a {identity}"),
        );
    }
    check_summary(
        o,
        e.closed.as_ref(),
        &[e.handoff.as_ref(), e.invoked.as_ref(), result.at.as_ref()],
    );
    if wire06 {
        check_publication06(o, &e, result);
        wire06::check_metadata(o, e.message.as_ref(), e.vote.as_ref(), e.sizes.as_ref());
    }
    check_metadata(
        o,
        &e.metadata_status,
        e.vote.as_ref(),
        e.sizes.as_ref(),
        result.outcome == ACCEPTED,
    );
    e
}

fn check_publication06(o: &Object<'_>, e: &AggregatePublication, result: &PublicationResult) {
    let dispatch = e.origin_dispatch.as_ref();
    if (result.stage == "local" || missing_is(e.invoked.as_ref(), &[NOT_REACHED]))
        && !missing_is(dispatch, &[NOT_REACHED])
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
        if admission.outcome == REJECTED
            && (result.stage != "local" || !["failed", "cancelled"].contains(&result.outcome.as_str()))
        {
            o.fail(
                "handoff_admission",
                format_args!("rejected handoff requires a local failure or cancellation"),
            );
        }
        check_summary(o, e.closed.as_ref(), &[e.handoff.as_ref(), admission.at.as_ref()]);
    }
    check_summary(
        o,
        e.closed.as_ref(),
        &[e.handoff.as_ref(), e.invoked.as_ref(), dispatch],
    );
}

fn check_summary(o: &Object<'_>, closed: Option<&Closed>, points: &[Option<&Point>]) {
    let Some(closed_at) = closed.and_then(|c| c.at.as_ref()) else {
        return;
    };
    let times = points
        .iter()
        .filter_map(|p| p.and_then(|p| p.time.as_ref()))
        .chain([closed_at]);
    let mut last: HashMap<&str, u64> = HashMap::new();
    for t in times {
        let mono = val(t.mono_ns.as_ref());
        if last.get(t.process_id.as_str()).is_some_and(|&prev| mono < prev) {
            o.fail(
                "closed",
                format_args!("monotonic boundaries of {} are out of order", t.process_id),
            );
            return;
        }
        last.insert(&t.process_id, mono);
    }
}

fn check_metadata(o: &Object<'_>, status: &str, v: Option<&Vote>, s: Option<&Sizes>, trusted: bool) {
    let (Some(v), Some(s)) = (v, s) else {
        return;
    };
    if status != DECODED {
        return;
    }
    let bits = v.aggregation_bits.as_ref();
    let bit_length = bits.and_then(|b| b.bit_length.as_ref()).map(|b| b.value);
    let (raw, positions) = bitlist(o, bits);
    let signers = v.signers.as_ref().map(|s| s.value);

    if let (Some(signers), Some(length)) = (signers, bit_length)
        && signers > length
    {
        o.fail("vote.signers", format_args!("exceeds the bit length"));
    }
    if let (Some(_), Some(signers)) = (&raw, signers)
        && signers != positions
    {
        o.fail(
            "vote.signers",
            format_args!("{signers} does not match the bitlist popcount {positions}"),
        );
    }
    if trusted {
        if v.committee_index_missing == "invalid_committee_bits" {
            o.fail(
                "vote.committee_index",
                format_args!("an accepted or usable aggregate has valid committee bits"),
            );
        }
        let members = v
            .committee
            .as_ref()
            .and_then(|c| c.members.as_ref())
            .map(|m| m.value);
        if let (Some(members), Some(length)) = (members, bit_length)
            && members != length
        {
            o.fail(
                "vote.committee.members",
                format_args!("an accepted or usable aggregate matches its committee length"),
            );
        }
    }
    if let Some(ssz) = s.ssz_bytes.as_ref().map(|v| v.value) {
        if s.proof_bytes.as_ref().is_some_and(|p| p.value > ssz) {
            o.fail("sizes.proof_bytes", format_args!("exceeds ssz_bytes"));
        }
        if raw.as_ref().is_some_and(|raw| raw.len() as u64 > ssz) {
            o.fail("sizes.ssz_bytes", format_args!("smaller than the bitlist"));
        }
    }
}

fn bitlist(o: &Object<'_>, b: Option<&AggregationBits>) -> (Option<Vec<u8>>, u64) {
    let Some(b) = b else {
        return (None, 0);
    };
    let Some(length) = b.bit_length.as_ref().map(|l| l.value) else {
        return (None, 0);
    };
    if b.ssz.is_empty() {
        return (None, 0);
    }
    let path = "vote.aggregation_bits.ssz";
    let raw = match hex::decode(b.ssz.get(2..).unwrap_or_default()) {
        Ok(raw) => raw,
        Err(e) => {
            o.fail(path, format_args!("{e}"));
            return (None, 0);
        }
    };
    let want = length / 8 + 1;
    if raw.len() as u64 != want {
        o.fail(
            path,
            format_args!("has {} bytes, want {want} for {length} bits", raw.len()),
        );
        return (None, 0);
    }
    let delimiter = 1u8 << (length % 8);
    let last = raw.last().copied().unwrap_or_default();
    if last & delimiter == 0 {
        o.fail(path, format_args!("missing SSZ delimiter"));
        return (None, 0);
    }
    if u16::from(last) >= u16::from(delimiter) << 1 {
        o.fail(path, format_args!("nonzero bits above the delimiter"));
        return (None, 0);
    }
    let popcount = raw.iter().map(|b| u64::from(b.count_ones())).sum::<u64>();
    (Some(raw), popcount - 1)
}

pub(super) fn check_operation(
    o: &Object<'_>,
    w: Option<&Workload>,
    duty: Option<&Ref>,
    revision: Option<&UInt64Value>,
) {
    let default = Workload::default();
    let w = w.unwrap_or(&default);
    match w.kind.as_str() {
        COMMITTEE_KIND => {
            if w.vote_slot.is_none()
                || w.committee_index.is_none()
                || w.committees_per_slot.is_none()
                || w.committee_members.is_none()
                || w.signatures.is_none()
            {
                o.fail(
                    "workload",
                    format_args!(
                        "a committee workload has vote_slot, committee_index, committees_per_slot, committee_members and signatures"
                    ),
                );
            }
        }
        "merge" => {
            if w.vote_slots.is_none()
                || w.input_proofs.is_none()
                || w.input_messages.is_none()
                || w.sequence.is_none()
                || w.attempt_index.is_none()
                || w.raw_signatures.is_none()
                || w.plan.is_none()
                || w.plan_call_index.is_none()
            {
                o.fail(
                    "workload",
                    format_args!(
                        "a merge workload has vote_slots, input_proofs, input_messages, sequence, attempt_index, raw_signatures, plan and plan_call_index"
                    ),
                );
            } else if val(w.input_proofs.as_ref()) == 0 && val(w.raw_signatures.as_ref()) == 0 {
                o.fail(
                    "workload",
                    format_args!("a merge needs input proofs or raw signatures"),
                );
            }
        }
        _ => {}
    }
    if w.purpose == "proposal_preparation" && w.proposal_slot.is_none() {
        o.fail(
            "workload.proposal_slot",
            format_args!("required for proposal preparation"),
        );
    }
    if duty.is_none() != revision.is_none() {
        o.fail("duty", format_args!("duty and duty_revision occur together"));
    }
    if (w.purpose == "committee_duty" || w.purpose == "proposal_preparation") && duty.is_none() {
        o.fail("duty", format_args!("required for {}", w.purpose));
    }
}

pub(super) fn check_completed(o: &Object<'_>, c: &OperationCompleted) {
    if c.outcome == "success"
        && (c.output_proof_bytes.is_none()
            || c.ready_kind.is_empty()
            || point_time(c.ready.as_ref()).is_none())
    {
        o.fail(
            "outcome",
            format_args!("a success has output_proof_bytes, ready_kind and a ready time"),
        );
    }
    if c.caller_started.is_none() != c.caller_finished.is_none()
        || c.rpc_started.is_none() != c.rpc_finished.is_none()
    {
        o.fail(
            "timing_scope",
            format_args!("caller and rpc points occur in pairs"),
        );
    }
    let present = match c.timing_scope.as_str() {
        "caller" => Some(c.caller_started.is_some()),
        "rpc" => Some(c.rpc_started.is_some()),
        _ => None,
    };
    if let Some(present) = present
        && (!present
            || !missing_is(c.started.as_ref(), &[NOT_EXPOSED])
            || !missing_is(c.backend_finished.as_ref(), &[NOT_EXPOSED]))
    {
        o.fail(
            "timing_scope",
            format_args!(
                "{} timing has its own points and leaves backend points not_exposed",
                c.timing_scope
            ),
        );
    }
}
