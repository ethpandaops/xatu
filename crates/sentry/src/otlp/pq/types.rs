use opentelemetry_proto::tonic::common::v1::{AnyValue, any_value::Value};
use std::fmt::Write as _;
use xatu_proto::{
    pbjson_types::{StringValue, UInt64Value},
    xatu::telemetry::pq::{
        AggregationBits, Committee, Message, Point, Ref, Sizes, SlotList, SubmissionConcurrency, Time,
        TrafficCounts, TrafficScope, Vote, Workload,
    },
};

use crate::otlp::{
    decode::{HEX, Object, ROOT, is_uuid, quote, variant},
    record::{Record, SCHEMA_VERSION_06},
};

pub(super) const MISSING_KEY: &str = "missing";
pub(super) const NOT_EXPOSED: &str = "not_exposed";
const MAX_SSZ_CHARS: usize = 516;

pub(super) const POINT_MISSING: &[&str] = &["not_reached", NOT_EXPOSED, "not_applicable"];
pub(super) const REASONS: &[&str] = &[
    "none",
    "invalid",
    "duplicate",
    "already_covered",
    "missing_state",
    "no_inputs",
    "deadline",
    "reorg",
    "shutdown",
    "backend_error",
    "queue_full",
    "other",
    "decode_error",
    "early_gate",
    "dependency_timeout",
    "pool_error",
    "duplicate_suppressed",
    "accepted_zero_recipients",
];
const METADATA_STATUS: &[&str] = &["decoded", "malformed", "not_decoded", NOT_EXPOSED];
pub(super) const VERIFY_SCOPES: &[&str] = &["backend", "caller"];

/// The value of an optional wrapper, 0 when absent.
pub(super) fn val(v: Option<&UInt64Value>) -> u64 {
    v.map_or(0, |v| v.value)
}

pub(super) fn point_time(p: Option<&Point>) -> Option<&Time> {
    p.and_then(|p| p.time.as_ref())
}

pub(super) fn point_missing(p: Option<&Point>) -> &str {
    p.map_or("", |p| p.missing.as_str())
}

fn process_id(o: &Object<'_>, key: &str) -> String {
    let id = o.string(key, true);
    if !id.is_empty() && !is_uuid(&id) {
        o.fail(key, format_args!("{} is not a UUID", quote(&id)));
    }
    id
}

fn time_fields(o: &Object<'_>) -> Time {
    let t = Time {
        process_id: process_id(o, "process_id"),
        unix_ns: o.unix_nano("unix_ns", true),
        mono_ns: o.decimal("mono_ns", true),
    };
    o.done();
    t
}

pub(super) fn time_of(o: &Object<'_>, key: &str, required: bool) -> Option<Time> {
    let t = o.object(key, required)?;
    Some(time_fields(&t))
}

pub(super) fn point(o: &Object<'_>, key: &str, required: bool) -> Option<Point> {
    let p = o.object(key, required)?;
    if p.has(MISSING_KEY) {
        let missing = p.enumeration(MISSING_KEY, true, POINT_MISSING);
        p.done();
        return Some(Point { time: None, missing });
    }
    Some(Point {
        time: Some(time_fields(&p)),
        missing: String::new(),
    })
}

pub(super) fn ref_fields(o: &Object<'_>) -> Ref {
    let r = Ref {
        process_id: process_id(o, "process_id"),
        id: o.string("id", true),
    };
    o.done();
    r
}

pub(super) fn reference(o: &Object<'_>, key: &str, required: bool) -> Option<Ref> {
    let r = o.object(key, required)?;
    Some(ref_fields(&r))
}

pub(super) fn ref_list(o: &Object<'_>, key: &str, required: bool) -> (Vec<Ref>, bool) {
    let (values, present) = o.list(key, required);
    let refs = values
        .iter()
        .enumerate()
        .map(|(i, v)| ref_fields(&o.decoder().object_value(format!("{}.{i}", o.path(key)), Some(v))))
        .collect();
    (refs, present)
}

pub(super) fn message_fields(o: &Object<'_>, allow_not_created: bool, typed: bool) -> Message {
    let mut m = Message {
        topic: o.string("topic", true),
        ..Default::default()
    };
    if typed {
        m.transport = o.enumeration("transport", true, &["gossipsub", "waggle"]);
    }
    if allow_not_created && o.has(MISSING_KEY) {
        m.missing = o.enumeration(MISSING_KEY, true, &["not_created"]);
    } else if !typed {
        m.gossip_id = o.matching("gossip_id", true, &HEX);
    } else if m.transport == "gossipsub" {
        m.gossip_message_id = o.matching("gossip_message_id", true, &HEX);
    } else if m.transport == "waggle" {
        m.slot = o.uint("slot", true, 0);
        m.aggregator_index = o.uint("aggregator_index", true, 0);
        m.woof_header_root = o.matching("woof_header_root", true, &ROOT);
    }
    o.done();
    m
}

pub(super) fn message(o: &Object<'_>, key: &str, allow_not_created: bool, r: &Record<'_>) -> Option<Message> {
    let m = o.object(key, true)?;
    Some(message_fields(
        &m,
        allow_not_created,
        r.envelope.schema_version == SCHEMA_VERSION_06,
    ))
}

fn missing_or<'a>(
    o: &Object<'a>,
    key: &str,
    allowed: &[&str],
    value: impl FnOnce(&str, &'a AnyValue),
) -> String {
    let Some(v) = o.value(key, true) else {
        return String::new();
    };
    if matches!(v.value, Some(Value::KvlistValue(_))) {
        let m = o.decoder().object_value(o.path(key), Some(v));
        let reason = m.enumeration(MISSING_KEY, true, allowed);
        m.done();
        return reason;
    }
    value(&o.path(key), v);
    String::new()
}

fn uint_or_missing(o: &Object<'_>, key: &str, allowed: &[&str]) -> (Option<UInt64Value>, String) {
    let mut n = None;
    let reason = missing_or(o, key, allowed, |path, v| {
        n = o.decoder().uint_value(path, Some(v));
    });
    (n, reason)
}

fn root_or_missing(o: &Object<'_>, key: &str) -> String {
    let mut root = String::new();
    missing_or(o, key, &[NOT_EXPOSED], |path, v| {
        root = o.decoder().string_value(path, Some(v));
        if !root.is_empty() && !ROOT.is_match(&root) {
            o.decoder()
                .fail(path, format_args!("{} is not a 32-byte root", quote(&root)));
        }
    });
    root
}

fn aggregation_bits(o: &Object<'_>, key: &str) -> Option<AggregationBits> {
    let a = o.object(key, true)?;
    let mut bits = AggregationBits::default();
    if a.has(MISSING_KEY) && !a.has("bit_length") {
        bits.missing = a.enumeration(MISSING_KEY, true, &[NOT_EXPOSED]);
    } else if a.has(MISSING_KEY) {
        bits.bit_length = a.uint("bit_length", true, 2049);
        bits.missing = a.enumeration(MISSING_KEY, true, &["limit_exceeded"]);
    } else {
        bits.bit_length = a.uint("bit_length", true, 0);
        bits.ssz = a.matching("ssz", true, &HEX);
        if val(bits.bit_length.as_ref()) > 2048 || bits.ssz.len() > MAX_SSZ_CHARS {
            a.fail("ssz", format_args!("bitlist exceeds 2048 data bits"));
        }
    }
    a.done();
    Some(bits)
}

fn committee(o: &Object<'_>, key: &str) -> Option<Committee> {
    let c = o.object(key, true)?;
    let mut result = Committee::default();
    if c.has(MISSING_KEY) {
        result.missing = c.enumeration(MISSING_KEY, true, &["not_checked", "missing_state", NOT_EXPOSED]);
    } else {
        result.members = c.uint("members", true, 0);
        result.state_root = root_or_missing(&c, "state_root");
    }
    c.done();
    Some(result)
}

fn vote(o: &Object<'_>, key: &str) -> Option<Vote> {
    let v = o.object(key, false)?;
    let mut result = Vote {
        slot: uint_or_missing(&v, "slot", &[NOT_EXPOSED]).0,
        ..Default::default()
    };
    (result.committee_index, result.committee_index_missing) =
        uint_or_missing(&v, "committee_index", &[NOT_EXPOSED, "invalid_committee_bits"]);
    result.attestation_data_root = root_or_missing(&v, "attestation_data_root");
    result.signers = uint_or_missing(&v, "signers", &[NOT_EXPOSED]).0;
    result.aggregation_bits = aggregation_bits(&v, "aggregation_bits");
    result.committee = committee(&v, "committee");
    v.done();
    Some(result)
}

fn sizes(o: &Object<'_>, key: &str) -> Option<Sizes> {
    let s = o.object(key, false)?;
    let result = Sizes {
        ssz_bytes: uint_or_missing(&s, "ssz_bytes", &[NOT_EXPOSED]).0,
        compressed_payload_bytes: uint_or_missing(&s, "compressed_payload_bytes", &[NOT_EXPOSED]).0,
        proof_bytes: uint_or_missing(&s, "proof_bytes", &[NOT_EXPOSED]).0,
    };
    s.done();
    Some(result)
}

pub(super) fn metadata(o: &Object<'_>) -> (String, Option<Vote>, Option<Sizes>) {
    let status = o.enumeration("metadata_status", true, METADATA_STATUS);
    let v = vote(o, "vote");
    let s = sizes(o, "sizes");
    let decoded = status == "decoded";
    if decoded != v.is_some() || decoded != s.is_some() {
        o.fail(
            "metadata_status",
            format_args!("vote and sizes must be present exactly when metadata_status is decoded"),
        );
    }
    (status, v, s)
}

fn slot_list(o: &Object<'_>, key: &str) -> Option<SlotList> {
    let (values, present) = o.list(key, false);
    if !present {
        return None;
    }
    let slots = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            o.decoder()
                .uint_value(&format!("{}.{i}", o.path(key)), Some(v))
                .map_or(0, |n| n.value)
        })
        .collect();
    Some(SlotList { slots })
}

pub(super) fn workload(o: &Object<'_>, key: &str) -> Option<Workload> {
    let w = o.object(key, true)?;
    let result = Workload {
        kind: w.enumeration("kind", true, &["committee", "merge"]),
        purpose: w.enumeration(
            "purpose",
            true,
            &["committee_duty", "proposal_preparation", "reusable_preparation"],
        ),
        committee_index: w.uint("committee_index", false, 0),
        committees_per_slot: w.uint("committees_per_slot", false, 1),
        committee_members: w.uint("committee_members", false, 1),
        signatures: w.uint("signatures", false, 0),
        proposal_slot: w.uint("proposal_slot", false, 0),
        vote_slot: w.uint("vote_slot", false, 0),
        vote_slots: slot_list(&w, "vote_slots"),
        input_proofs: w.uint("input_proofs", false, 0),
        input_messages: w.uint("input_messages", false, 1),
        raw_signatures: w.uint("raw_signatures", false, 0),
        sequence: reference(&w, "sequence", false),
        attempt_index: w.uint("attempt_index", false, 1),
        baseline: reference(&w, "baseline", false),
        plan: reference(&w, "plan", false),
        plan_call_index: w.uint("plan_call_index", false, 1),
        previous_retained_result: reference(&w, "previous_retained_result", false),
    };
    w.done();
    Some(result)
}

pub(super) fn submission_concurrency(o: &Object<'_>, key: &str) -> Option<SubmissionConcurrency> {
    let s = o.object(key, false)?;
    let result = SubmissionConcurrency {
        sampled: time_of(&s, "sampled", true),
        pool: s.string("pool", true),
        active_jobs_excluding_self: s.uint("active_jobs_excluding_self", true, 0),
        queued_jobs_excluding_self: s.uint("queued_jobs_excluding_self", true, 0),
    };
    s.done();
    Some(result)
}

pub(super) fn traffic_scope(o: &Object<'_>, key: &str, copy_basis: &str) -> Option<TrafficScope> {
    let s = o.object(key, true)?;
    let result = TrafficScope {
        code_location: s.string("code_location", true),
        payload_encoding: s.enumeration(
            "payload_encoding",
            true,
            &["compressed", "uncompressed", "unavailable"],
        ),
        copy_basis: s.enumeration("copy_basis", true, &[copy_basis, "unavailable"]),
    };
    s.done();
    Some(result)
}

pub(super) fn traffic_counts(o: &Object<'_>, key: &str) -> Option<TrafficCounts> {
    let c = o.object(key, true)?;
    let mut result = TrafficCounts::default();
    if c.has(MISSING_KEY) {
        result.missing = c.enumeration(MISSING_KEY, true, &[NOT_EXPOSED, "not_observed"]);
    } else {
        result.payload_bytes = c.uint("payload_bytes", true, 0);
        result.message_copies = c.uint("message_copies", true, 0);
    }
    c.done();
    Some(result)
}

/// A string as Go's `encoding/json` marshals it.
fn json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' | '"' => {
                out.push('\\');
                out.push(c);
            }
            '\u{8}' => out.push_str(r"\b"),
            '\u{c}' => out.push_str(r"\f"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                let _ = write!(out, r"\u{:04x}", u32::from(c));
            }
            c if c < ' ' => {
                let _ = write!(out, r"\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub(super) fn json_object(o: &Object<'_>, key: &str) -> Option<StringValue> {
    let m = o.object(key, false)?;
    let mut b = String::from("{");
    for (i, k) in m.keys().iter().enumerate() {
        if i > 0 {
            b.push(',');
        }
        json_string(k, &mut b);
        b.push(':');
        match variant(m.value(k, true)) {
            Some(Value::StringValue(s)) => json_string(s, &mut b),
            Some(Value::IntValue(n)) => b.push_str(&n.to_string()),
            Some(Value::BoolValue(v)) => b.push_str(&v.to_string()),
            _ => m.fail(k, format_args!("want a string, integer or boolean")),
        }
    }
    b.push('}');
    Some(StringValue { value: b })
}
