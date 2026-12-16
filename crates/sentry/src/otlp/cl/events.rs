use std::collections::HashSet;

use opentelemetry_proto::tonic::common::v1::any_value::Value;
use xatu_proto::{
    pbjson_types::UInt64Value,
    xatu::telemetry::cl::{
        Context, Coverage, Hook, Message, Object as ClObject, ObjectProcessed, ObjectPublished,
        ObjectReceived, ObjectStage, Point, Time, TrafficContext, TrafficDescriptor,
    },
};

use super::bandwidth::capability;
use super::{SCHEMA_VERSION_05, error_type, votes, wire05};
use crate::otlp::{
    decode::{GOSSIP_ID, Object, ROOT, UINT64, list, quote},
    record::{Record, SCHEMA_VERSION_06},
};

pub(super) const MISSING_KEY: &str = "missing";
pub(super) const NOT_EXPOSED: &str = "not_exposed";
pub(super) const NOT_APPLICABLE: &str = "not_applicable";
pub(super) const NOT_DECODED: &str = "not_decoded";
pub(super) const BEACON_BLOCK: &str = "beacon_block";
pub(super) const ENVELOPE: &str = "execution_payload_envelope";
pub(super) const REASON_NONE: &str = "none";
pub(super) const UNKNOWN: &str = "unknown";
const REPLAY: &str = "replay";
pub(super) const ORIGINATOR: &str = "originator";
pub(super) const CANCELLED: &str = "cancelled";
pub(super) const ACCEPTED: &str = "accepted";
const NOT_OBSERVED: &str = "not_observed";
pub(super) const ERROR_OUTCOME: &str = "error";
const STAGE_IMPORT: &str = "import";
const STAGE_DATA_AVAILABILITY: &str = "data_availability";
const INVALID_OBJECT: &str = "invalid_object";

pub(super) const OBJECT_KINDS: &[&str] = &[BEACON_BLOCK, ENVELOPE];
const HOOK_STATUSES: &[&str] = &["available", NOT_EXPOSED, NOT_APPLICABLE];
pub(super) const POINT_MISSING: &[&str] = &["not_reached", NOT_EXPOSED, NOT_APPLICABLE];
const YES_NO_UNKNOWN: &[&str] = &["yes", "no", UNKNOWN];
const SOURCES: &[&str] = &["gossip", "rpc", "api", "self", REPLAY];
pub(super) const ROLES: &[&str] = &[ORIGINATOR, "api_submission", "republication", UNKNOWN];
const PROCESS_FAILED: &[&str] = &[
    "rejected",
    "decode_error",
    ERROR_OUTCOME,
    "dropped",
    "expired",
    CANCELLED,
];
pub(super) const TRAFFIC_CATEGORIES: &[&str] = &[
    "attestation",
    "aggregate",
    BEACON_BLOCK,
    ENVELOPE,
    "data_availability",
    "other_cl_gossip",
];

pub(super) fn point_time(p: Option<&Point>) -> Option<&Time> {
    p.and_then(|p| p.time.as_ref())
}

pub(super) fn point_missing(p: Option<&Point>) -> &str {
    p.map_or("", |p| p.missing.as_str())
}

pub(super) fn object_missing(o: Option<&ClObject>) -> &str {
    o.map_or("", |o| o.missing.as_str())
}

fn val(v: Option<&UInt64Value>) -> u64 {
    v.map_or(0, |v| v.value)
}

pub(super) fn context(o: &Object<'_>, r: &Record<'_>) -> (Context, String) {
    let mut c = Context {
        envelope: Some(r.envelope.clone()),
        client_revision: o.string("client_revision", true),
        instrumentation_revision: o.string("instrumentation_revision", true),
        protocol: o.string("protocol", true),
        protocol_variant: o.string("protocol_variant", true),
        gossip_id_rule: o.string("gossip_id_rule", true),
        deployment_ref: o.string("deployment_ref", true),
        ..Default::default()
    };
    if let Some(chain) = o.object("chain", true) {
        c.genesis_validators_root = chain.matching("genesis_validators_root", true, &ROOT);
        c.genesis_time_unix_seconds = chain.uint("genesis_time_unix_seconds", true, 0);
        c.slot_duration_ns = positive(&chain, "slot_duration_ns");
        if val(c.genesis_time_unix_seconds.as_ref()) > u64::from(u32::MAX) {
            chain.fail(
                "genesis_time_unix_seconds",
                format_args!("beyond the DateTime range"),
            );
        }
        chain.done();
    }
    if let Some(clock) = o.object("clock", true) {
        let id = clock.string("source_process_id", true);
        if !id.is_empty() && id != r.envelope.process_id {
            clock.fail(
                "source_process_id",
                format_args!("{} is not the emitting process", quote(&id)),
            );
        }
        c.wall_resolution_ns = positive(&clock, "wall_resolution_ns");
        c.monotonic_resolution_ns = positive(&clock, "monotonic_resolution_ns");
        c.monotonic_origin = clock.string("monotonic_origin", true);
        clock.done();
    }
    let (values, _) = o.list("coverage", true);
    if values.is_empty() || values.len() > OBJECT_KINDS.len() {
        o.fail(
            "coverage",
            format_args!("want 1 or 2 entries, got {}", values.len()),
        );
    }
    let mut kinds = HashSet::new();
    for (i, v) in values.iter().enumerate() {
        let path = format!("{}.{i}", o.path("coverage"));
        let cov = coverage(
            &o.decoder().object_value(path.clone(), Some(v)),
            votes::object_kinds(r),
        );
        if kinds.contains(&cov.object_kind) {
            o.decoder().fail(
                &path,
                format_args!("duplicate object_kind {}", quote(&cov.object_kind)),
            );
        }
        kinds.insert(cov.object_kind.clone());
        c.coverage.push(cov);
    }
    let vote = c
        .coverage
        .iter()
        .find(|coverage| votes::is_vote(&coverage.object_kind));
    let vote_kind = vote.map_or("", |coverage| coverage.object_kind.as_str());
    if let Some(coverage) = vote {
        if c.coverage.len() != 1 {
            o.fail(
                "coverage",
                format_args!("a vote profile requires a separate context"),
            );
        }
        if coverage.receipt_identity == votes::NATIVE_ID && c.gossip_id_rule == NOT_APPLICABLE {
            o.fail(
                "gossip_id_rule",
                format_args!("a native receipt identity requires a gossip ID rule"),
            );
        }
    }
    if let Some(limits) = o.object("limits", true) {
        c.dedup_slots = constant(&limits, "dedup_slots", if vote.is_some() { 4 } else { 64 });
        let max_receipts = if vote_kind == votes::ATTESTATION {
            16384
        } else {
            4096
        };
        c.max_tracked_receipts = constant(&limits, "max_tracked_receipts", max_receipts);
        c.summary_timeout_slots = constant(&limits, "summary_timeout_slots", 2);
        limits.done();
    }
    match vote_kind {
        votes::ATTESTATION => {
            votes::attestation_policy(o, &mut c);
            c.attestation_subscriptions = hook(o, "attestation_subscriptions");
        }
        votes::PTC => c.ptc_sampling = votes::ptc_sampling(o),
        _ => {}
    }
    (c, String::new())
}

fn coverage(o: &Object<'_>, object_kinds: &[&str]) -> Coverage {
    let object_kind = o.enumeration("object_kind", true, object_kinds);
    let is_vote = votes::is_vote(&object_kind);
    let mut c = Coverage {
        object_kind,
        receipt_after_decompression: o.enumeration("receipt_after_decompression", true, YES_NO_UNKNOWN),
        receipt_after_deduplication: o.enumeration("receipt_after_deduplication", true, YES_NO_UNKNOWN),
        receipt_after_validation_queue: o.enumeration("receipt_after_validation_queue", true, YES_NO_UNKNOWN),
        receive_sources: if is_vote {
            enum_list(o, "receive_sources", 0, votes::RECEIVE_SOURCES)
        } else {
            enum_list(o, "receive_sources", 1, SOURCES)
        },
        publication_roles: enum_list(o, "publication_roles", 0, ROLES),
        ..Default::default()
    };
    if let Some(h) = o.object("hooks", true) {
        c.handoff = hook(&h, "handoff");
        c.network_result = hook(&h, "network_result");
        c.receipt = hook(&h, "receipt");
        c.decode = hook(&h, "decode");
        c.validation = hook(&h, "validation");
        c.import_hook = hook(&h, "import");
        c.payload_available = hook(&h, "payload_available");
        c.execution_validation = hook(&h, "execution_validation");
        h.done();
    }
    if is_vote {
        votes::receipt_coverage(o, &mut c);
    }
    o.done();
    c
}

fn hook(o: &Object<'_>, key: &str) -> Option<Hook> {
    let h = o.object(key, true)?;
    let result = Hook {
        status: h.enumeration("status", true, HOOK_STATUSES),
        description: h.string("description", true),
    };
    h.done();
    Some(result)
}

pub(super) fn object_published(o: &Object<'_>, r: &Record<'_>) -> (ObjectPublished, String) {
    let mut p = ObjectPublished {
        envelope: Some(r.envelope.clone()),
        publication_id: local_id(o, r, "publication"),
        object_kind: o.enumeration("object_kind", true, OBJECT_KINDS),
        role: o.enumeration("role", true, ROLES),
        handoff: time_of(o, r, "handoff"),
        invoked: point(o, r, "invoked"),
        returned: point(o, r, "returned"),
        terminal: time_of(o, r, "terminal"),
        outcome: o.enumeration(
            "outcome",
            true,
            &[ACCEPTED, "failed", "duplicate_suppressed", NOT_OBSERVED],
        ),
        reason: o.enumeration(
            "reason",
            true,
            &[
                REASON_NONE,
                "duplicate",
                "no_peers",
                "queue_full",
                "encode_error",
                "invalid",
                CANCELLED,
                "timeout",
                "other",
            ],
        ),
        ..Default::default()
    };
    p.object = object(o, &p.object_kind);
    p.message = message(o);
    (p.origin_basis, p.origin_reference) = publication_origin(o, p.object.as_ref(), &p.role);

    match p.outcome.as_str() {
        ACCEPTED => {
            require_times(
                o,
                "an accepted publication needs invoked and returned times",
                &[p.invoked.as_ref(), p.returned.as_ref()],
            );
            require_reason(o, &p.reason, &[REASON_NONE]);
        }
        "duplicate_suppressed" => require_reason(o, &p.reason, &["duplicate"]),
        "failed" => {
            if p.reason == REASON_NONE || p.reason == "duplicate" {
                o.fail(
                    "reason",
                    format_args!("{} is not a failure reason", quote(&p.reason)),
                );
            }
        }
        NOT_OBSERVED => {
            require_reason(o, &p.reason, &["timeout"]);
            if point_missing(p.returned.as_ref()) != NOT_EXPOSED {
                o.fail(
                    "returned",
                    format_args!("an unobserved result must be not_exposed"),
                );
            }
        }
        _ => {}
    }
    occurred_at(o, r, p.terminal.as_ref());
    ordered(
        o,
        p.terminal.as_ref(),
        &[
            p.handoff.as_ref(),
            point_time(p.invoked.as_ref()),
            point_time(p.returned.as_ref()),
        ],
    );
    let error_type = error_type(&p.outcome, &p.reason, &["failed", NOT_OBSERVED]);
    (p, error_type)
}

pub(super) fn publication_origin(o: &Object<'_>, obj: Option<&ClObject>, role: &str) -> (String, String) {
    let mut basis = String::new();
    let mut reference = String::new();
    if let Some(origin) = o.object("origin", true) {
        basis = origin.enumeration("basis", true, &["local_duty", "configured_producer", UNKNOWN]);
        if basis != UNKNOWN && !basis.is_empty() {
            reference = origin.string("reference", true);
        }
        origin.done();
    }
    if object_missing(obj) == NOT_DECODED {
        o.fail(
            "object",
            format_args!("a publication already has a decoded object"),
        );
    } else if role == ORIGINATOR && basis == UNKNOWN {
        o.fail("origin", format_args!("an originator needs origin evidence"));
    } else if role != ORIGINATOR && basis != UNKNOWN {
        o.fail("origin", format_args!("only an originator has origin evidence"));
    }
    (basis, reference)
}

pub(super) fn object_received(o: &Object<'_>, r: &Record<'_>) -> (ObjectReceived, String) {
    let receipt_id = local_id(o, r, "receipt");
    let object_kind = o.enumeration("object_kind", true, votes::object_kinds(r));
    let is_vote = votes::is_vote(&object_kind);
    let mut p = ObjectReceived {
        envelope: Some(r.envelope.clone()),
        receipt_id,
        object_kind,
        message: message(o),
        source: o.enumeration(
            "source",
            true,
            if is_vote { votes::RECEIVE_SOURCES } else { SOURCES },
        ),
        received: time_of(o, r, "received"),
        ..Default::default()
    };
    if is_vote {
        p.object = votes::object(o, &p.object_kind, p.message.as_ref(), true);
        if p.object_kind == votes::ATTESTATION {
            p.attestation_subnet = votes::attestation_subnet(o);
        }
    }
    if p.source == REPLAY && r.envelope.mode != REPLAY {
        o.fail("source", format_args!("a replayed delivery needs mode replay"));
    }
    occurred_at(o, r, p.received.as_ref());
    (p, String::new())
}

pub(super) fn object_processed(o: &Object<'_>, r: &Record<'_>) -> (ObjectProcessed, String) {
    if matches!(
        r.envelope.schema_version.as_str(),
        SCHEMA_VERSION_05 | SCHEMA_VERSION_06
    ) {
        let p = wire05::object_processed(o, r);
        let t = error_type(&p.outcome, &p.reason, wire05::PROCESS_FAILED);
        if !t.is_empty() {
            return (p, t);
        }
        let (outcome, reason) = p
            .admission
            .as_ref()
            .map_or(("", ""), |a| (a.outcome.as_str(), a.reason.as_str()));
        let t = error_type(outcome, reason, &[wire05::REJECTED]);
        return (p, t);
    }
    let p = object_processed04(o, r);
    let t = error_type(&p.outcome, &p.reason, PROCESS_FAILED);
    (p, t)
}

fn object_processed04(o: &Object<'_>, r: &Record<'_>) -> ObjectProcessed {
    let outcomes: Vec<&str> = [ACCEPTED, "ignored", "deferred"]
        .into_iter()
        .chain(PROCESS_FAILED.iter().copied())
        .collect();
    let mut p = ObjectProcessed {
        envelope: Some(r.envelope.clone()),
        attempt_id: local_id(o, r, "attempt"),
        receipt_id: local_id(o, r, "receipt"),
        object_kind: o.enumeration("object_kind", true, OBJECT_KINDS),
        admitted: time_of(o, r, "admitted"),
        decode_started: point(o, r, "decode_started"),
        decode_finished: point(o, r, "decode_finished"),
        validation_started: point(o, r, "validation_started"),
        validation_finished: point(o, r, "validation_finished"),
        terminal: time_of(o, r, "terminal"),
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
                "decode_error",
                "timeout",
                CANCELLED,
                "other",
            ],
        ),
        ..Default::default()
    };
    p.object = object(o, &p.object_kind);
    p.message = message(o);

    if let Some(readiness) = o.object("readiness", true) {
        p.imported = point(&readiness, r, "imported");
        p.payload_available = point(&readiness, r, "payload_available");
        p.execution_validated = point(&readiness, r, "execution_validated");
        p.execution_status = readiness.enumeration(
            "execution_status",
            true,
            &[
                "valid",
                "invalid",
                "syncing",
                ACCEPTED,
                NOT_OBSERVED,
                NOT_APPLICABLE,
            ],
        );
        readiness.done();
        check_readiness(&readiness, &p);
    }

    if p.outcome == ACCEPTED {
        if !object_missing(p.object.as_ref()).is_empty() {
            o.fail("object", format_args!("an accepted object must be decoded"));
        }
        require_times(
            o,
            "an accepted attempt needs validation times",
            &[p.validation_started.as_ref(), p.validation_finished.as_ref()],
        );
        require_reason(o, &p.reason, &[REASON_NONE]);
    } else if p.outcome == "decode_error" {
        if object_missing(p.object.as_ref()) != NOT_DECODED {
            o.fail("object", format_args!("a decode failure has no decoded object"));
        }
        if point_time(p.validation_started.as_ref()).is_some()
            || point_time(p.validation_finished.as_ref()).is_some()
        {
            o.fail(
                "validation_started",
                format_args!("a decode failure has no validation"),
            );
        }
    }
    if !error_type(&p.outcome, "", PROCESS_FAILED).is_empty() && p.reason == REASON_NONE {
        o.fail("reason", format_args!("a failed attempt needs a reason"));
    }
    occurred_at(o, r, p.terminal.as_ref());
    ordered(
        o,
        p.terminal.as_ref(),
        &[
            p.admitted.as_ref(),
            point_time(p.decode_started.as_ref()),
            point_time(p.decode_finished.as_ref()),
            point_time(p.validation_started.as_ref()),
            point_time(p.validation_finished.as_ref()),
        ],
    );
    ordered(o, p.terminal.as_ref(), &[point_time(p.imported.as_ref())]);
    ordered(
        o,
        p.terminal.as_ref(),
        &[point_time(p.payload_available.as_ref())],
    );
    ordered(
        o,
        p.terminal.as_ref(),
        &[point_time(p.execution_validated.as_ref())],
    );
    p
}

fn check_readiness(o: &Object<'_>, p: &ObjectProcessed) {
    let responded = point_time(p.execution_validated.as_ref()).is_some();
    let status = p.execution_status.as_str();
    if p.object_kind == BEACON_BLOCK
        && (point_missing(p.payload_available.as_ref()) != NOT_APPLICABLE
            || point_missing(p.execution_validated.as_ref()) != NOT_APPLICABLE
            || status != NOT_APPLICABLE)
    {
        o.fail(
            "execution_status",
            format_args!("payload availability and execution results are not applicable to blocks"),
        );
    } else if responded && (status == NOT_OBSERVED || status == NOT_APPLICABLE) {
        o.fail(
            "execution_status",
            format_args!("an execution response needs a status"),
        );
    } else if !responded && status != NOT_OBSERVED && status != NOT_APPLICABLE && !status.is_empty() {
        o.fail(
            "execution_status",
            format_args!("status {} needs an execution response", quote(status)),
        );
    }
}

pub(super) fn object_stage(o: &Object<'_>, r: &Record<'_>) -> (ObjectStage, String) {
    let mut p = ObjectStage {
        envelope: Some(r.envelope.clone()),
        stage_id: local_id(o, r, "stage_id"),
        object_kind: o.enumeration("object_kind", true, OBJECT_KINDS),
        stage: o.enumeration(
            "stage",
            true,
            &[STAGE_IMPORT, STAGE_DATA_AVAILABILITY, "execution"],
        ),
        observed: time_of(o, r, "observed"),
        outcome: o.enumeration(
            "outcome",
            true,
            &[
                "success",
                "valid",
                "invalid",
                "syncing",
                ACCEPTED,
                ERROR_OUTCOME,
                CANCELLED,
            ],
        ),
        reason: o.enumeration(
            "reason",
            true,
            &[
                REASON_NONE,
                INVALID_OBJECT,
                "invalid_block_hash",
                "storage_error",
                "rpc_error",
                "timeout",
                CANCELLED,
                "other",
            ],
        ),
        ..Default::default()
    };
    p.object = object(o, &p.object_kind);
    p.message = message(o);
    (p.related_receipt_id, p.related_receipt_missing) = related_id(o, r, "related_receipt");
    (p.related_attempt_id, p.related_attempt_missing) = related_id(o, r, "related_attempt");

    if !object_missing(p.object.as_ref()).is_empty() {
        o.fail("object", format_args!("a stage result needs a decoded object"));
    }
    if p.object_kind == BEACON_BLOCK && !p.stage.is_empty() && p.stage != STAGE_IMPORT {
        o.fail("stage", format_args!("blocks only have an import stage"));
    }
    let outcomes: &[&str] = if p.stage == "execution" {
        &["valid", "invalid", "syncing", ACCEPTED, ERROR_OUTCOME, CANCELLED]
    } else {
        &["success", ERROR_OUTCOME, CANCELLED]
    };
    if !outcomes.contains(&p.outcome.as_str()) && !p.outcome.is_empty() {
        o.fail(
            "outcome",
            format_args!(
                "{} is not an outcome of stage {}",
                quote(&p.outcome),
                quote(&p.stage)
            ),
        );
    }
    match p.outcome.as_str() {
        "success" | "valid" | "syncing" | ACCEPTED => require_reason(o, &p.reason, &[REASON_NONE]),
        "invalid" => require_reason(o, &p.reason, &[INVALID_OBJECT, "invalid_block_hash"]),
        ERROR_OUTCOME => {
            let mut reasons = vec!["storage_error", "rpc_error", "timeout", "other"];
            if matches!(
                r.envelope.schema_version.as_str(),
                SCHEMA_VERSION_05 | SCHEMA_VERSION_06
            ) && (p.stage == STAGE_IMPORT || p.stage == STAGE_DATA_AVAILABILITY)
            {
                reasons.push(INVALID_OBJECT);
            }
            require_reason(o, &p.reason, &reasons);
        }
        CANCELLED => require_reason(o, &p.reason, &[CANCELLED]),
        _ => {}
    }
    occurred_at(o, r, p.observed.as_ref());
    let failures: &[&str] = if matches!(
        r.envelope.schema_version.as_str(),
        SCHEMA_VERSION_05 | SCHEMA_VERSION_06
    ) {
        &["invalid", ERROR_OUTCOME]
    } else {
        &["invalid", ERROR_OUTCOME, CANCELLED]
    };
    let t = error_type(&p.outcome, &p.reason, failures);
    (p, t)
}

pub(super) fn traffic_context(o: &Object<'_>, r: &Record<'_>) -> (TrafficContext, String) {
    let mut c = TrafficContext {
        envelope: Some(r.envelope.clone()),
        network: o.string("network", true),
        genesis_validators_root: o.matching("genesis_validators_root", true, &ROOT),
        genesis_time_unix_ns: o.unix_nano("genesis_time_unix_ns", true),
        slot_duration_ns: positive(o, "slot_duration_ns"),
        client_version: o.string("client_version", true),
        network_library_revision: o.string("network_library_revision", true),
        instrumentation_revision: o.string("instrumentation_revision", true),
        deployment_ref: o.string("deployment_ref", true),
        subscription_config_ref: o.string("subscription_config_ref", true),
        descriptors: Vec::new(),
        stream_io: None,
        rpc_io: None,
        waggle_io: None,
        protocol_io: None,
    };
    let (values, _) = o.list("descriptors", true);
    if values.len() < 6 || values.len() > 16 {
        o.fail(
            "descriptors",
            format_args!("want 6 to 16 descriptors, got {}", values.len()),
        );
    }
    let mut series = HashSet::new();
    for (i, v) in values.iter().enumerate() {
        let path = format!("{}.{i}", o.path("descriptors"));
        let d = o.decoder().object_value(path.clone(), Some(v));
        let mut desc = TrafficDescriptor {
            id: 0,
            category: d.enumeration("category", true, TRAFFIC_CATEGORIES),
            protocol: d.enumeration("protocol", true, &["gossipsub"]),
            representation: d.enumeration(
                "representation",
                true,
                &["complete_payload", "partial_body", "partial_metadata"],
            ),
            encoding: d.enumeration("encoding", true, &["snappy", "uncompressed", "opaque"]),
            rx: capability(&d, "rx"),
            tx: capability(&d, "tx"),
        };
        if let Some(id) = d.uint("id", true, 0)
            && id.value != i as u64
        {
            d.fail("id", format_args!("want contiguous IDs from 0, got {}", id.value));
        }
        desc.id = i as u32;
        let key = format!("{}/{}", desc.category, desc.representation);
        if series.contains(&key) {
            o.decoder()
                .fail(&path, format_args!("duplicate descriptor {key}"));
        } else {
            series.insert(key);
        }
        d.done();
        c.descriptors.push(desc);
    }
    (c, String::new())
}

pub(super) fn local_process(o: &Object<'_>, r: &Record<'_>) {
    let id = o.string("process_id", true);
    if !id.is_empty() && id != r.envelope.process_id {
        o.fail(
            "process_id",
            format_args!("{} is not the emitting process", quote(&id)),
        );
    }
}

pub(super) fn local_id(o: &Object<'_>, r: &Record<'_>, key: &str) -> String {
    let Some(reference) = o.object(key, true) else {
        return String::new();
    };
    local_process(&reference, r);
    let id = reference.string("id", true);
    reference.done();
    id
}

fn related_id(o: &Object<'_>, r: &Record<'_>, key: &str) -> (String, String) {
    let Some(reference) = o.object(key, true) else {
        return (String::new(), String::new());
    };
    let mut id = String::new();
    let mut missing = String::new();
    if reference.has(MISSING_KEY) {
        missing = reference.enumeration(MISSING_KEY, true, &[NOT_EXPOSED, NOT_APPLICABLE]);
    } else {
        local_process(&reference, r);
        id = reference.string("id", true);
    }
    reference.done();
    (id, missing)
}

fn time_fields(o: &Object<'_>, r: &Record<'_>) -> Time {
    local_process(o, r);
    let t = Time {
        unix_ns: o.unix_nano("unix_ns", true),
        mono_ns: o.decimal("mono_ns", true),
    };
    o.done();
    t
}

pub(super) fn time_of(o: &Object<'_>, r: &Record<'_>, key: &str) -> Option<Time> {
    let t = o.object(key, true)?;
    Some(time_fields(&t, r))
}

pub(super) fn point(o: &Object<'_>, r: &Record<'_>, key: &str) -> Option<Point> {
    let p = o.object(key, true)?;
    if p.has(MISSING_KEY) {
        let missing = p.enumeration(MISSING_KEY, true, POINT_MISSING);
        p.done();
        return Some(Point { time: None, missing });
    }
    Some(Point {
        time: Some(time_fields(&p, r)),
        missing: String::new(),
    })
}

pub(super) fn message(o: &Object<'_>) -> Option<Message> {
    let m = o.object("message", true)?;
    let mut result = Message::default();
    if m.has(MISSING_KEY) {
        result.missing = m.enumeration(MISSING_KEY, true, &[NOT_EXPOSED, NOT_APPLICABLE]);
    } else {
        result.topic = m.string("topic", true);
        result.gossip_id = m.matching("gossip_id", true, &GOSSIP_ID);
    }
    m.done();
    Some(result)
}

pub(super) fn object(o: &Object<'_>, kind: &str) -> Option<ClObject> {
    let obj = o.object("object", true)?;
    let mut result = ClObject::default();
    if obj.has(MISSING_KEY) {
        result.missing = obj.enumeration(MISSING_KEY, true, &[NOT_DECODED, NOT_EXPOSED]);
        obj.done();
        return Some(result);
    }
    let k = obj.enumeration("kind", true, OBJECT_KINDS);
    if !k.is_empty() && k != kind {
        obj.fail(
            "kind",
            format_args!("{} differs from object_kind {}", quote(&k), quote(kind)),
        );
    }
    result.slot = obj.uint("slot", true, 0);
    result.beacon_block_root = root_or_missing(&obj, "beacon_block_root");
    if kind == ENVELOPE {
        result.builder_index = uint64_decimal(&obj, "builder_index");
        result.execution_block_hash = root_or_missing(&obj, "execution_block_hash");
        result.signed_envelope_root = root_or_missing(&obj, "signed_envelope_root");
    } else {
        result.proposer_index = obj.uint("proposer_index", true, 0);
    }
    obj.done();
    Some(result)
}

pub(super) fn root_or_missing(o: &Object<'_>, key: &str) -> String {
    let Some(v) = o.value(key, true) else {
        return String::new();
    };
    if matches!(v.value, Some(Value::KvlistValue(_))) {
        let m = o.decoder().object_value(o.path(key), Some(v));
        m.enumeration(MISSING_KEY, true, &[NOT_EXPOSED]);
        m.done();
        return String::new();
    }
    let root = o.decoder().string_value(&o.path(key), Some(v));
    if !root.is_empty() && !ROOT.is_match(&root) {
        o.fail(key, format_args!("{} is not a 32-byte root", quote(&root)));
        return String::new();
    }
    root
}

pub(super) fn uint64_decimal(o: &Object<'_>, key: &str) -> Option<UInt64Value> {
    let s = o.matching(key, true, &UINT64);
    if s.is_empty() {
        return None;
    }
    if let Ok(value) = s.parse::<u64>() {
        return Some(UInt64Value { value });
    }
    o.fail(key, format_args!("{} exceeds uint64", quote(&s)));
    None
}

fn positive(o: &Object<'_>, key: &str) -> Option<UInt64Value> {
    let n = o.decimal(key, true);
    if n.as_ref().is_some_and(|n| n.value == 0) {
        o.fail(key, format_args!("must be positive"));
    }
    n
}

fn constant(o: &Object<'_>, key: &str, want: u64) -> Option<UInt64Value> {
    let n = o.uint(key, true, 0);
    if n.as_ref().is_some_and(|n| n.value != want) {
        o.fail(key, format_args!("must be {want}"));
    }
    n
}

fn enum_list(o: &Object<'_>, key: &str, minimum: usize, allowed: &[&str]) -> Vec<String> {
    let (values, _) = o.list(key, true);
    if values.len() < minimum {
        o.fail(key, format_args!("want at least {minimum} entries"));
    }
    let mut result: Vec<String> = Vec::with_capacity(values.len());
    for (i, v) in values.iter().enumerate() {
        let path = format!("{}.{i}", o.path(key));
        let s = o.decoder().string_value(&path, Some(v));
        if !allowed.contains(&s.as_str()) {
            o.decoder().fail(
                &path,
                format_args!("{} is not one of {}", quote(&s), list(allowed)),
            );
        } else if result.contains(&s) {
            o.decoder().fail(&path, format_args!("duplicate {}", quote(&s)));
        }
        result.push(s);
    }
    result
}

pub(super) fn require_reason(o: &Object<'_>, reason: &str, allowed: &[&str]) {
    if !reason.is_empty() && !allowed.contains(&reason) {
        o.fail(
            "reason",
            format_args!(
                "{} is not one of {} for this outcome",
                quote(reason),
                list(allowed)
            ),
        );
    }
}

fn require_times(o: &Object<'_>, message: &str, points: &[Option<&Point>]) {
    if points.iter().any(|p| p.is_some_and(|p| p.time.is_none())) {
        o.fail("outcome", format_args!("{message}"));
    }
}

pub(super) fn occurred_at(o: &Object<'_>, r: &Record<'_>, t: Option<&Time>) {
    if let Some(unix_ns) = t.and_then(|t| t.unix_ns.as_ref())
        && r.time_ns as u64 != unix_ns.value
    {
        o.fail(
            "timestamp",
            format_args!(
                "record timestamp {} is not the occurrence time {}",
                r.time_ns, unix_ns.value
            ),
        );
    }
}

pub(super) fn ordered(o: &Object<'_>, terminal: Option<&Time>, times: &[Option<&Time>]) {
    let mut last = 0u64;
    for t in times.iter().copied().chain([terminal]) {
        let Some(mono) = t.and_then(|t| t.mono_ns.as_ref()) else {
            continue;
        };
        if mono.value < last {
            o.fail("mono_ns", format_args!("monotonic boundaries are out of order"));
            return;
        }
        last = mono.value;
    }
}
