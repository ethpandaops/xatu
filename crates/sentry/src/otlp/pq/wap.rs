mod acceleration;

pub(super) use acceleration::capture as acceleration;
use opentelemetry_proto::tonic::common::v1::{AnyValue, any_value::Value};
use xatu_proto::xatu::telemetry::pq::{
    AggregateProcessed, AggregateTransports, DutyCompleted, Message, Point, Time, Wap, WapHook, WapRequests,
    WapService, WapSuppression,
};

use super::{
    types::{MISSING_KEY, NOT_EXPOSED, point, point_time, time_of, val},
    wire05,
    wire06::{PIECE_COUNT, Receive, is_waggle, message_fields, mono, uint32},
};
use crate::otlp::{
    decode::{Object, WAP_REQUEST_TAG, variant},
    record::Record,
};

const UNREACHED: u32 = u32::MAX;
const OBSERVED: &str = "observed";
const COVERAGE: &[&str] = &[OBSERVED, NOT_EXPOSED, "not_applicable", "disabled"];
const MAX_COUNT: u32 = u16::MAX as u32;

pub(super) fn context(o: &Object<'_>, transports: Option<&AggregateTransports>) -> Option<Wap> {
    let w = o.object("wap", false)?;
    let result = Wap {
        requests: hook(&w, "requests"),
        request_writes: hook(&w, "request_writes"),
        suppression_ready: hook(&w, "suppression_ready"),
        suppression: hook(&w, "suppression"),
        service: hook(&w, "service"),
        acceleration: acceleration::hook(&w),
    };
    w.done();
    let waggle = transports.and_then(|t| t.waggle.as_ref());
    if observed(result.requests.as_ref())
        && !waggle.is_some_and(|t| {
            t.piece_progress.as_ref().is_some_and(|h| h.coverage == OBSERVED)
                && t.incomplete_receive
                    .as_ref()
                    .is_some_and(|h| h.coverage == OBSERVED)
        })
    {
        w.fail(
            "requests",
            format_args!("requires observed Waggle progress and incomplete receive"),
        );
    }
    if observed(result.request_writes.as_ref()) && !observed(result.requests.as_ref()) {
        w.fail("request_writes", format_args!("requires observed requests"));
    }
    if result
        .acceleration
        .as_ref()
        .is_some_and(|h| h.coverage == OBSERVED)
        && !observed(result.requests.as_ref())
    {
        w.fail("acceleration", format_args!("requires observed requests"));
    }
    for (key, hook) in [
        ("suppression_ready", &result.suppression_ready),
        ("service", &result.service),
    ] {
        if observed(hook.as_ref()) && waggle.is_none() {
            w.fail(key, format_args!("requires Waggle transport"));
        }
    }
    Some(result)
}

fn hook(o: &Object<'_>, key: &str) -> Option<WapHook> {
    let h = o.object(key, true)?;
    let hook = WapHook {
        coverage: h.enumeration("coverage", true, COVERAGE),
        description: h.string("description", true),
    };
    h.done();
    Some(hook)
}

fn observed(hook: Option<&WapHook>) -> bool {
    hook.is_some_and(|h| h.coverage == OBSERVED)
}

pub(super) fn requests(o: &Object<'_>, receive: &Receive<'_>) -> Option<WapRequests> {
    let w = o.object("wap_requests", false)?;
    let started = time_of(&w, "started", true);
    let sample = w.enumeration("sample", true, &["ordinary", "duty", "both"]);
    let (first_available_us, first_available_us_missing) =
        optional_vector(&w, "first_available_us", true, UNREACHED);
    let (first_request, _) = w.list("first_request_us", true);
    let first_request_us = piece_vector(&w, "first_request_us", first_request, UNREACHED);
    let (first_write_us, first_write_us_missing) = optional_vector(&w, "first_write_us", false, UNREACHED);
    let (providers_at_request, providers_at_request_missing) =
        optional_vector(&w, "providers_at_request", true, MAX_COUNT);
    let (retries, retries_missing) = optional_vector(&w, "retries", true, MAX_COUNT);
    let (timeouts, timeouts_missing) = optional_vector(&w, "timeouts", true, MAX_COUNT);
    let (tags, tags_present) = w.list("first_write_tags", false);
    let first_write_tags = if tags_present {
        if first_write_us.len() != PIECE_COUNT {
            w.fail(
                "first_write_tags",
                format_args!("requires an observed write vector"),
            );
        }
        if tags.len() != PIECE_COUNT {
            w.fail(
                "first_write_tags",
                format_args!("must contain exactly {PIECE_COUNT} tags"),
            );
        }
        tags.iter()
            .take(PIECE_COUNT)
            .enumerate()
            .map(|(i, tag)| match variant(Some(tag)) {
                Some(Value::StringValue(s)) if s.is_empty() || WAP_REQUEST_TAG.is_match(s) => s.clone(),
                _ => {
                    w.fail(
                        "first_write_tags",
                        format_args!("invalid request tag at index {i}"),
                    );
                    String::new()
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    w.done();
    let request = WapRequests {
        started,
        sample,
        first_available_us,
        first_available_us_missing,
        first_request_us,
        first_write_us,
        first_write_us_missing,
        providers_at_request,
        providers_at_request_missing,
        retries,
        retries_missing,
        timeouts,
        timeouts_missing,
        first_write_tags,
    };
    check_requests(&w, receive, &request);
    Some(request)
}

fn optional_vector(o: &Object<'_>, key: &str, required: bool, max: u32) -> (Vec<u32>, String) {
    match variant(o.value(key, required)) {
        Some(Value::KvlistValue(kvs)) => {
            let marker = o
                .decoder()
                .object(o.path(key), crate::otlp::decode::key_values(&kvs.values));
            let missing = marker.enumeration(MISSING_KEY, true, &[NOT_EXPOSED]);
            marker.done();
            (Vec::new(), missing)
        }
        Some(Value::ArrayValue(items)) => (piece_vector(o, key, &items.values, max), String::new()),
        Some(_) => {
            o.fail(key, format_args!("expected a piece vector or missing marker"));
            (Vec::new(), String::new())
        }
        None => (Vec::new(), String::new()),
    }
}

fn piece_vector(o: &Object<'_>, key: &str, values: &[AnyValue], max: u32) -> Vec<u32> {
    if values.len() != PIECE_COUNT {
        o.fail(key, format_args!("must contain exactly {PIECE_COUNT} values"));
        return Vec::new();
    }
    uint_vector(o, key, values, max)
}

fn uint_vector(o: &Object<'_>, key: &str, values: &[AnyValue], max: u32) -> Vec<u32> {
    let path = o.path(key);
    values
        .iter()
        .enumerate()
        .filter_map(|(i, value)| {
            let path = format!("{path}.{i}");
            let n = uint32(o.decoder(), &path, value)?;
            if n > max {
                o.decoder().fail(&path, format_args!("integer exceeds {max}"));
                return None;
            }
            Some(n)
        })
        .collect()
}

fn check_requests(o: &Object<'_>, receive: &Receive<'_>, request: &WapRequests) {
    let Some(progress) = receive.progress else {
        o.fail(
            "started",
            format_args!("WAP requests require sampled Waggle progress"),
        );
        return;
    };
    let Some(started) = request.started.as_ref() else {
        return;
    };
    if receive
        .tracking
        .is_some_and(|tracker| tracker.process_id != started.process_id)
    {
        o.fail("started", format_args!("must use the tracker clock"));
    }
    for point in [
        progress.header_ready.as_ref(),
        progress.first_valid_piece.as_ref(),
        receive.ready,
    ] {
        if let Some(at) = point_time(point)
            && (started.process_id != at.process_id || mono(started) > mono(at))
        {
            o.fail(
                "started",
                format_args!("must precede progress on the tracker clock"),
            );
        }
    }
    if let Some(end) = receive
        .occurrence
        .filter(|end| end.process_id == started.process_id)
    {
        if let Some(limit) = elapsed_us(started, end) {
            for (key, offsets) in [
                ("first_available_us", &request.first_available_us),
                ("first_request_us", &request.first_request_us),
                ("first_write_us", &request.first_write_us),
            ] {
                check_offsets(o, key, offsets, limit);
            }
        } else {
            o.fail("started", format_args!("must precede tracker closure"));
        }
    }
    for (index, &admitted) in request.first_request_us.iter().enumerate() {
        let write = request.first_write_us.get(index).copied().unwrap_or(UNREACHED);
        if write < admitted {
            o.fail(
                "first_write_us",
                format_args!("write precedes admission at index {index}"),
            );
        }
        if request
            .first_write_tags
            .get(index)
            .is_some_and(|tag| !tag.is_empty())
            && write == UNREACHED
        {
            o.fail(
                "first_write_tags",
                format_args!("tag without a write at index {index}"),
            );
        }
        let retries = request.retries.get(index);
        let timeouts = request.timeouts.get(index);
        if admitted == UNREACHED
            && [request.providers_at_request.get(index), retries, timeouts]
                .into_iter()
                .flatten()
                .any(|&n| n != 0)
        {
            o.fail(
                "first_request_us",
                format_args!("count without admission at index {index}"),
            );
        }
        if retries
            .zip(timeouts)
            .is_some_and(|(&retries, &timeouts)| timeouts > retries + 1)
        {
            o.fail(
                "timeouts",
                format_args!("more timeouts than admitted attempts at index {index}"),
            );
        }
    }
}

fn elapsed_us(start: &Time, end: &Time) -> Option<u64> {
    if start.process_id != end.process_id {
        return None;
    }
    mono(end).checked_sub(mono(start)).map(|ns| ns / 1_000)
}

fn check_offsets(o: &Object<'_>, key: &str, offsets: &[u32], limit: u64) {
    if offsets
        .iter()
        .any(|&offset| offset != UNREACHED && u64::from(offset) > limit)
    {
        o.fail(key, format_args!("offset after observation closure"));
    }
}

pub(super) fn suppression_ready(o: &Object<'_>, event: &AggregateProcessed) -> Option<Point> {
    let ready = point(o, "wap_suppression_ready", false)?;
    if !is_waggle(event.message.as_ref()) {
        o.fail("wap_suppression_ready", format_args!("requires Waggle transport"));
    }
    if ready.time.is_some() {
        if event.metadata_status != "decoded"
            || ["rejected", "not_reached"].contains(&event.outcome.as_str())
            || event
                .admission
                .as_ref()
                .is_some_and(|a| ["rejected", "not_reached", "pending"].contains(&a.outcome.as_str()))
        {
            o.fail(
                "wap_suppression_ready",
                format_args!("invalid visibility point for this attempt"),
            );
        }
        wire05::check_summary(
            o,
            event.closed.as_ref(),
            &[event.submitted.as_ref(), event.started.as_ref(), Some(&ready)],
        );
    }
    Some(ready)
}

pub(super) fn suppression(o: &Object<'_>, duty: &DutyCompleted) -> Option<WapSuppression> {
    let w = o.object("wap_suppression", false)?;
    let checked = time_of(&w, "checked", true);
    let decision = w.enumeration("decision", true, &["suppress", "proceed"]);
    let covering_message = waggle_message(&w, "covering_message", false);
    w.done();
    if duty.kind != "committee" || (decision == "suppress" && duty.outcome != "suppressed") {
        w.fail(
            "decision",
            format_args!("decision does not match the committee duty"),
        );
    }
    if covering_message
        .as_ref()
        .is_some_and(|message| decision != "suppress" || message.slot != duty.slot)
    {
        w.fail(
            "covering_message",
            format_args!("covering message conflicts with the decision or duty slot"),
        );
    }
    if let Some(checked) = checked.as_ref()
        && [duty.terminal.as_ref(), point_time(duty.published_at.as_ref())]
            .into_iter()
            .flatten()
            .any(|point| checked.process_id == point.process_id && mono(checked) > mono(point))
    {
        w.fail(
            "checked",
            format_args!("check occurs after publication or closure on the same clock"),
        );
    }
    Some(WapSuppression {
        checked,
        decision,
        covering_message,
    })
}

fn waggle_message(o: &Object<'_>, key: &str, required: bool) -> Option<Message> {
    let m = message_fields(&o.object(key, required)?, false);
    if m.transport != "waggle" {
        o.fail(key, format_args!("requires Waggle transport"));
    }
    Some(m)
}

pub(super) fn service(o: &Object<'_>, r: &Record<'_>) -> WapService {
    let message = waggle_message(o, "message", true);
    let request_received = time_of(o, "request_received", true);
    let terminal = time_of(o, "terminal", true);
    let request_tag = o.matching("request_tag", false, &WAP_REQUEST_TAG);
    let (indices, _) = o.list("requested_indices", true);
    let (offsets, _) = o.list("response_offsets_us", true);
    let (requested_indices, response_offsets_us) =
        if indices.is_empty() || indices.len() > PIECE_COUNT || indices.len() != offsets.len() {
            o.fail(
                "requested_indices",
                format_args!("expected 1 to {PIECE_COUNT} indices with matching response offsets"),
            );
            (Vec::new(), Vec::new())
        } else {
            (
                uint_vector(o, "requested_indices", indices, PIECE_COUNT as u32 - 1),
                uint_vector(o, "response_offsets_us", offsets, UNREACHED),
            )
        };
    if requested_indices.windows(2).any(|pair| pair[0] >= pair[1]) {
        o.fail("requested_indices", format_args!("must be strictly ascending"));
    }
    if let (Some(start), Some(end)) = (&request_received, &terminal) {
        if end.process_id != r.envelope.process_id || val(end.unix_ns.as_ref()) != r.time_ns as u64 {
            o.fail(
                "terminal",
                format_args!("must match the emitting process and source timestamp"),
            );
        }
        if let Some(limit) = elapsed_us(start, end) {
            check_offsets(o, "response_offsets_us", &response_offsets_us, limit);
        } else {
            o.fail(
                "request_received",
                format_args!("must precede closure on the provider clock"),
            );
        }
    }
    WapService {
        envelope: Some(r.envelope.clone()),
        message,
        request_received,
        requested_indices,
        response_offsets_us,
        request_tag,
        terminal,
    }
}
