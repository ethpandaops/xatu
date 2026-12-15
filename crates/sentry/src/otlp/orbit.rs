use opentelemetry_proto::tonic::common::v1::any_value::Value;
use xatu_proto::{
    pbjson_types::UInt64Value,
    xatu::{
        decorated_event::Data,
        event::Name,
        telemetry::orbit::{
            BlockVerification, Chain, Clock, Closure, Context, CountOrGap, DutyCompleted, DutyRevisionOrGap,
            DutyScheduled, EligibleCounts, Hook, Hooks, Packing, Point, ProposalAttempt, Ref, RefOrGap,
            RootOrGap, SelectedCounts, SignatureLimits, SlashingBudget, Time,
        },
    },
};

use super::{
    Converter,
    decode::{Decoder, FORK_DIGEST, Object, ROOT, UUID, variant},
    record::{ERROR_TYPE_ATTRIBUTE, ORBIT_PREFIX, Record, SCHEMA_VERSION_06},
};

const NOT_REACHED: &str = "not_reached";
const NOT_EXPOSED: &str = "not_exposed";
const NOT_APPLICABLE: &str = "not_applicable";
const MISSING: &[&str] = &[NOT_REACHED, NOT_EXPOSED, NOT_APPLICABLE];
const MAX_ORBIT_LABEL_LENGTH: usize = 256;
const MAX_HOOK_DESCRIPTION_LENGTH: usize = 2048;

macro_rules! converter {
    ($name:literal, $kind:ident, $decode:ident) => {
        Converter {
            event_name: concat!("eth.orbit.", $name),
            schema_version: SCHEMA_VERSION_06,
            convert: |record, event| {
                let decoder = Decoder::with_strict_values(true);
                let payload = payload(&decoder, record);
                let data = $decode(&payload, record);
                payload.done();
                if let Some(error) = decoder.err() {
                    return Err(format!("eth.orbit.{}: {error}", $name));
                }
                if let Some(header) = &mut event.event {
                    header.name = Name::$kind as i32;
                }
                event.data = Some(Data::$kind(data));
                Ok(())
            },
        }
    };
}

pub(super) fn converters() -> [Converter; 5] {
    [
        converter!("context", OtelOrbitContext, context),
        converter!("duty_scheduled", OtelOrbitDutyScheduled, duty_scheduled),
        converter!("duty_completed", OtelOrbitDutyCompleted, duty_completed),
        converter!("proposal_attempt", OtelOrbitProposalAttempt, proposal_attempt),
        converter!(
            "block_verification",
            OtelOrbitBlockVerification,
            block_verification
        ),
    ]
}

fn payload<'a>(decoder: &'a Decoder, record: &'a Record<'a>) -> Object<'a> {
    decoder.object(
        "orbit".into(),
        record.attributes.iter().filter_map(|attribute| {
            let key = attribute.key.as_str();
            if key.starts_with("pq.") || key.starts_with("eth.cl.") {
                decoder.fail(key, format_args!("attribute from a different telemetry family"));
            }
            let field = if key == ERROR_TYPE_ATTRIBUTE {
                key
            } else {
                let field = key.strip_prefix(ORBIT_PREFIX)?;
                if field == ERROR_TYPE_ATTRIBUTE {
                    decoder.fail(key, format_args!("error.type is outside the Orbit payload"));
                }
                field
            };
            Some((field, attribute.value.as_ref()))
        }),
    )
}

fn text(object: &Object<'_>, key: &str, max_length: usize) -> String {
    let text = object.string(key, true);
    if text.chars().count() > max_length {
        object.fail(key, format_args!("string exceeds {max_length} characters"));
    }
    text
}

fn time_fields(object: &Object<'_>) -> Time {
    Time {
        process_id: object.matching("process_id", true, &UUID),
        unix_ns: object.unix_nano("unix_ns", true),
        mono_ns: object.decimal("mono_ns", true),
    }
}

fn time(object: &Object<'_>, key: &str) -> Option<Time> {
    let object = object.object(key, true)?;
    let time = time_fields(&object);
    object.done();
    Some(time)
}

fn point(object: &Object<'_>, key: &str) -> Option<Point> {
    let object = object.object(key, true)?;
    let point = if object.has("missing") {
        Point {
            time: None,
            missing: object.enumeration("missing", true, MISSING),
        }
    } else {
        Point {
            time: Some(time_fields(&object)),
            missing: String::new(),
        }
    };
    object.done();
    Some(point)
}

fn ref_fields(object: &Object<'_>) -> Ref {
    Ref {
        process_id: object.matching("process_id", true, &UUID),
        id: text(object, "id", MAX_ORBIT_LABEL_LENGTH),
    }
}

fn reference(object: &Object<'_>, key: &str) -> Option<Ref> {
    let object = object.object(key, true)?;
    let reference = ref_fields(&object);
    object.done();
    Some(reference)
}

fn ref_or_gap(object: &Object<'_>, key: &str) -> Option<RefOrGap> {
    let object = object.object(key, true)?;
    let reference = if object.has("missing") {
        RefOrGap {
            reference: None,
            missing: object.enumeration("missing", true, MISSING),
        }
    } else {
        RefOrGap {
            reference: Some(ref_fields(&object)),
            missing: String::new(),
        }
    };
    object.done();
    Some(reference)
}

fn duty_revision(object: &Object<'_>) -> Option<DutyRevisionOrGap> {
    let object = object.object("duty", true)?;
    let revision = if object.has("missing") {
        DutyRevisionOrGap {
            missing: object.enumeration("missing", true, MISSING),
            ..Default::default()
        }
    } else {
        DutyRevisionOrGap {
            duty: reference(&object, "duty"),
            revision: object.uint("revision", true, 0),
            missing: String::new(),
        }
    };
    object.done();
    Some(revision)
}

fn root_or_gap(object: &Object<'_>, key: &str) -> Option<RootOrGap> {
    if matches!(variant(object.value(key, true)), Some(Value::KvlistValue(_))) {
        let object = object.object(key, true)?;
        let missing = object.enumeration("missing", true, MISSING);
        object.done();
        Some(RootOrGap {
            root: String::new(),
            missing,
        })
    } else {
        Some(RootOrGap {
            root: object.matching(key, true, &ROOT),
            missing: String::new(),
        })
    }
}

fn count_or_gap(object: &Object<'_>, key: &str) -> Option<CountOrGap> {
    if matches!(variant(object.value(key, true)), Some(Value::KvlistValue(_))) {
        let object = object.object(key, true)?;
        let missing = object.enumeration("missing", true, MISSING);
        object.done();
        Some(CountOrGap { count: None, missing })
    } else {
        object.uint(key, true, 0).map(|count| CountOrGap {
            count: Some(count),
            missing: String::new(),
        })
    }
}

fn number(count: Option<&CountOrGap>) -> Option<u64> {
    count?.count.as_ref().map(|n| n.value)
}

fn counter_gap(count: Option<&CountOrGap>) -> &str {
    count.map_or("", |count| &count.missing)
}

fn point_gap(point: Option<&Point>) -> &str {
    point.map_or("", |point| &point.missing)
}

fn point_time(point: Option<&Point>) -> Option<&Time> {
    point?.time.as_ref()
}

fn closure(object: &Object<'_>, unknown: bool) -> Option<Closure> {
    let object = object.object("closed", true)?;
    let at = time(&object, "at");
    let cause = if unknown {
        object.enumeration("cause", true, &["expired", "interrupted"])
    } else {
        object.enumeration("cause", true, &["resolved"])
    };
    object.done();
    Some(Closure { at, cause })
}

fn require_local(object: &Object<'_>, key: &str, process_id: &str, record: &Record<'_>) {
    if process_id != record.envelope.process_id {
        object.fail(key, format_args!("process ID must belong to the emitter"));
    }
}

fn require_occurrence(object: &Object<'_>, key: &str, point: Option<&Time>, record: &Record<'_>) {
    if let Some(point) = point {
        require_local(object, key, &point.process_id, record);
        if point.unix_ns.as_ref().map(|n| n.value) != Some(record.time_ns as u64) {
            object.fail(key, format_args!("UTC must equal the source log timestamp"));
        }
    }
}

fn require_order(object: &Object<'_>, key: &str, points: &[Option<&Time>]) {
    let mut previous = None::<&Time>;
    for point in points.iter().flatten() {
        if previous.is_some_and(|previous| {
            previous.process_id == point.process_id
                && previous.mono_ns.as_ref().map(|n| n.value) > point.mono_ns.as_ref().map(|n| n.value)
        }) {
            object.fail(key, format_args!("reversed process-local timing"));
        }
        previous = Some(point);
    }
}

fn error_type(object: &Object<'_>, failure: bool, reason: &str) -> String {
    let observed = object.string(ERROR_TYPE_ATTRIBUTE, failure);
    if (failure && observed != reason) || (!failure && object.has(ERROR_TYPE_ATTRIBUTE)) {
        object.fail(
            ERROR_TYPE_ATTRIBUTE,
            format_args!("must match the failure outcome and reason"),
        );
    }
    observed
}

fn bounded_reason(object: &Object<'_>, outcome: &str, reasons: &[(&str, &[&str])]) -> String {
    let allowed = reasons
        .iter()
        .find_map(|(name, reasons)| (*name == outcome).then_some(*reasons))
        .unwrap_or(&["none"]);
    object.enumeration("reason", true, allowed)
}

fn hook(object: &Object<'_>, key: &str) -> Option<Hook> {
    let object = object.object(key, true)?;
    let hook = Hook {
        status: object.enumeration("status", true, &["available", NOT_EXPOSED, NOT_APPLICABLE]),
        description: text(&object, "description", MAX_HOOK_DESCRIPTION_LENGTH),
    };
    object.done();
    Some(hook)
}

fn context(object: &Object<'_>, record: &Record<'_>) -> Context {
    let chain = object.object("chain", true).map(|chain| {
        let data = Chain {
            genesis_validators_root: chain.matching("genesis_validators_root", true, &ROOT),
            genesis_time_unix_seconds: chain.uint("genesis_time_unix_seconds", true, 0),
            slot_duration_ns: chain.decimal("slot_duration_ns", true),
        };
        chain.done();
        data
    });
    let clock = object.object("clock", true).map(|clock| {
        let data = Clock {
            source_process_id: clock.matching("source_process_id", true, &UUID),
            wall_resolution_ns: clock.decimal("wall_resolution_ns", true),
            monotonic_resolution_ns: clock.decimal("monotonic_resolution_ns", true),
            monotonic_origin: text(&clock, "monotonic_origin", MAX_ORBIT_LABEL_LENGTH),
        };
        require_local(&clock, "source_process_id", &data.source_process_id, record);
        clock.done();
        data
    });
    let hooks = object.object("hooks", true).map(|hooks| {
        let data = Hooks {
            duty: hook(&hooks, "duty"),
            packing: hook(&hooks, "packing"),
            verification: hook(&hooks, "verification"),
        };
        hooks.done();
        data
    });
    let signature_limits = object.object("signature_limits", true).map(|limits| {
        let data = SignatureLimits {
            total: limits.uint("total", true, 1),
            orbit: limits.uint("orbit", true, 0),
            attester_slashing: limits.uint("attester_slashing", true, 0),
            xmss_signature_bytes: limits.uint("xmss_signature_bytes", true, 1),
        };
        let value = |n: Option<&UInt64Value>| n.map(|n| n.value);
        let total = value(data.total.as_ref());
        for (key, subcap) in [
            ("orbit", data.orbit.as_ref()),
            ("attester_slashing", data.attester_slashing.as_ref()),
        ] {
            if value(subcap) > total {
                limits.fail(key, format_args!("subcap exceeds combined signature cap"));
            }
        }
        limits.done();
        data
    });
    Context {
        envelope: Some(record.envelope.clone()),
        chain,
        fork_digest: object.matching("fork_digest", true, &FORK_DIGEST),
        client_revision: text(object, "client_revision", MAX_ORBIT_LABEL_LENGTH),
        instrumentation_revision: text(object, "instrumentation_revision", MAX_ORBIT_LABEL_LENGTH),
        deployment_ref: text(object, "deployment_ref", MAX_ORBIT_LABEL_LENGTH),
        clock,
        hooks,
        signature_limits,
    }
}

fn duty_scheduled(object: &Object<'_>, record: &Record<'_>) -> DutyScheduled {
    let duty = reference(object, "duty");
    if let Some(duty) = &duty {
        require_local(object, "duty", &duty.process_id, record);
    }
    let known = time(object, "known");
    require_occurrence(object, "known", known.as_ref(), record);
    DutyScheduled {
        envelope: Some(record.envelope.clone()),
        duty,
        revision: object.uint("revision", true, 0),
        slot: object.uint("slot", true, 0),
        proposer_index: object.uint("proposer_index", true, 0),
        known,
        scheduled_publish_unix_ns: object.unix_nano("scheduled_publish_unix_ns", true),
    }
}

fn duty_completed(object: &Object<'_>, record: &Record<'_>) -> DutyCompleted {
    let outcome = object.enumeration(
        "outcome",
        true,
        &[
            "published",
            "failed",
            "cancelled",
            "superseded",
            "missed_deadline",
            "unknown",
        ],
    );
    let reason = bounded_reason(
        object,
        &outcome,
        &[
            ("failed", &["construction", "signing", "publication", "other"]),
            ("cancelled", &["reorg", "shutdown", "other"]),
            ("superseded", &["schedule_changed", "reorg"]),
            ("missed_deadline", &["deadline"]),
        ],
    );
    let closed = closure(object, outcome == "unknown");
    let occurred = closed.as_ref().and_then(|closed| closed.at.as_ref());
    require_occurrence(object, "closed.at", occurred, record);
    let block_root = root_or_gap(object, "block_root");
    let published_at = point(object, "published_at");
    let published_time = point_time(published_at.as_ref());
    let publication_gap = point_gap(published_at.as_ref());
    let missed = outcome == "missed_deadline";
    if outcome == "published" {
        if published_time.is_none() && publication_gap != NOT_EXPOSED {
            object.fail(
                "published_at",
                format_args!("published duty requires an invocation or not_exposed"),
            );
        }
        if block_root
            .as_ref()
            .is_some_and(|root| root.root.is_empty() && root.missing != NOT_EXPOSED)
        {
            object.fail(
                "block_root",
                format_args!("published duty requires a signed root or not_exposed"),
            );
        }
    } else if (missed && publication_gap != NOT_REACHED)
        || (!missed && !matches!(publication_gap, NOT_REACHED | NOT_EXPOSED))
    {
        object.fail(
            "published_at",
            format_args!("invalid publication observation for the duty outcome"),
        );
    }
    let deadline_unix_ns = object.unix_nano("deadline_unix_ns", missed);
    if !missed && deadline_unix_ns.is_some() {
        object.fail(
            "deadline_unix_ns",
            format_args!("only allowed for a missed_deadline"),
        );
    }
    require_order(object, "published_at", &[published_time, occurred]);
    let error_type = error_type(object, outcome == "failed" || missed, &reason);
    DutyCompleted {
        envelope: Some(record.envelope.clone()),
        duty: reference(object, "duty"),
        revision: object.uint("revision", true, 0),
        slot: object.uint("slot", true, 0),
        proposer_index: object.uint("proposer_index", true, 0),
        closed,
        outcome,
        reason,
        proposal_attempt: ref_or_gap(object, "proposal_attempt"),
        block_root,
        cl_publication: ref_or_gap(object, "cl_publication"),
        published_at,
        deadline_unix_ns,
        error_type,
    }
}

fn selected_counts(object: &Object<'_>) -> Option<SelectedCounts> {
    let object = object.object("selected", true)?;
    let counts = SelectedCounts {
        core: count_or_gap(&object, "core"),
        orbit: count_or_gap(&object, "orbit"),
    };
    object.done();
    Some(counts)
}

fn eligible_counts(object: &Object<'_>) -> Option<EligibleCounts> {
    let object = object.object("eligible", true)?;
    let counts = EligibleCounts {
        scope: object.enumeration("scope", true, &["snapshot", "examined", NOT_REACHED, NOT_EXPOSED]),
        core: count_or_gap(&object, "core"),
        orbit: count_or_gap(&object, "orbit"),
    };
    if matches!(counts.scope.as_str(), NOT_REACHED | NOT_EXPOSED)
        && (counter_gap(counts.core.as_ref()) != counts.scope
            || counter_gap(counts.orbit.as_ref()) != counts.scope)
    {
        object.fail("scope", format_args!("eligibility gaps must match the scope"));
    }
    object.done();
    Some(counts)
}

fn packing(object: &Object<'_>, record: &Record<'_>, occurred: Option<&Time>) -> Option<Packing> {
    let object = object.object("packing", true)?;
    let selection_cut = point(&object, "selection_cut");
    let started = point(&object, "started");
    let finished = point(&object, "finished");
    let outcome = object.enumeration(
        "outcome",
        true,
        &["completed", "failed", "cancelled", NOT_REACHED, "unknown"],
    );
    let eligible = eligible_counts(&object);
    let selected = selected_counts(&object);
    let selection_time = point_time(selection_cut.as_ref());
    let start_time = point_time(started.as_ref());
    let finish_time = point_time(finished.as_ref());
    for (key, point) in [
        ("selection_cut", selection_time),
        ("started", start_time),
        ("finished", finish_time),
    ] {
        if let Some(point) = point {
            require_local(&object, key, &point.process_id, record);
        }
    }
    require_order(&object, "finished", &[start_time, finish_time, occurred]);
    require_order(&object, "selection_cut", &[selection_time, finish_time, occurred]);
    let start_gap = point_gap(started.as_ref());
    let finish_gap = point_gap(finished.as_ref());
    if outcome == "completed"
        && (!matches!(start_gap, "" | NOT_EXPOSED) || !matches!(finish_gap, "" | NOT_EXPOSED))
    {
        object.fail(
            "outcome",
            format_args!("completed packing requires observed or not_exposed timing"),
        );
    }
    if outcome == NOT_REACHED
        && (start_gap != NOT_REACHED
            || finish_gap != NOT_REACHED
            || point_gap(selection_cut.as_ref()) != NOT_REACHED
            || eligible
                .as_ref()
                .is_some_and(|counts| counts.scope != NOT_REACHED))
    {
        object.fail(
            "outcome",
            format_args!("unreached packing cannot have observed timing or eligibility"),
        );
    }
    if let Some(selected) = &selected {
        if matches!(outcome.as_str(), "failed" | "cancelled" | NOT_REACHED)
            && (counter_gap(selected.core.as_ref()) != NOT_REACHED
                || counter_gap(selected.orbit.as_ref()) != NOT_REACHED)
        {
            object.fail(
                "selected",
                format_args!("packing without a result requires not_reached selected counts"),
            );
        }
        if let Some(eligible) = &eligible {
            for (role, produced, assessed) in [
                ("core", selected.core.as_ref(), eligible.core.as_ref()),
                ("orbit", selected.orbit.as_ref(), eligible.orbit.as_ref()),
            ] {
                if number(produced)
                    .zip(number(assessed))
                    .is_some_and(|(produced, assessed)| produced > assessed)
                {
                    object.fail(
                        "selected",
                        format_args!("selected {role} signatures exceed assessed candidates"),
                    );
                }
            }
        }
    }
    let attester_slashing = object.object("attester_slashing", true).map(|budget| {
        let data = SlashingBudget {
            selected: count_or_gap(&budget, "selected"),
            reserved: count_or_gap(&budget, "reserved"),
        };
        budget.done();
        data
    });
    let ordinary_limit = count_or_gap(&object, "ordinary_limit");
    object.done();
    Some(Packing {
        selection_cut,
        started,
        finished,
        outcome,
        eligible,
        selected,
        attester_slashing,
        ordinary_limit,
    })
}

fn local_attempt(object: &Object<'_>, record: &Record<'_>) -> Option<Ref> {
    let attempt = reference(object, "attempt")?;
    require_local(object, "attempt", &attempt.process_id, record);
    Some(attempt)
}

fn proposal_attempt(object: &Object<'_>, record: &Record<'_>) -> ProposalAttempt {
    let outcome = object.enumeration("outcome", true, &["built", "failed", "cancelled", "unknown"]);
    let reason = bounded_reason(
        object,
        &outcome,
        &[
            ("failed", &["construction", "other"]),
            ("cancelled", &["reorg", "shutdown", "other"]),
        ],
    );
    let closed = closure(object, outcome == "unknown");
    let occurred = closed.as_ref().and_then(|closed| closed.at.as_ref());
    require_occurrence(object, "closed.at", occurred, record);
    let packing = packing(object, record, occurred);
    let error_type = error_type(object, outcome == "failed", &reason);
    ProposalAttempt {
        envelope: Some(record.envelope.clone()),
        attempt: local_attempt(object, record),
        duty: duty_revision(object),
        slot: object.uint("slot", true, 0),
        proposer_index: object.uint("proposer_index", true, 0),
        closed,
        outcome,
        reason,
        candidate_root: root_or_gap(object, "candidate_root"),
        packing,
        parent_root: root_or_gap(object, "parent_root"),
        error_type,
    }
}

fn block_verification(object: &Object<'_>, record: &Record<'_>) -> BlockVerification {
    let outcome = object.enumeration(
        "outcome",
        true,
        &["valid", "invalid", "failed", "cancelled", NOT_REACHED, "unknown"],
    );
    let reason = bounded_reason(
        object,
        &outcome,
        &[
            ("invalid", &["invalid_signature"]),
            ("failed", &["backend_error", "other"]),
            ("cancelled", &["cancelled"]),
            (NOT_REACHED, &["early_gate", "deferred", "cancelled", "other"]),
        ],
    );
    let closed = closure(object, outcome == "unknown");
    let occurred = closed.as_ref().and_then(|closed| closed.at.as_ref());
    require_occurrence(object, "closed.at", occurred, record);
    let started = point(object, "started");
    let finished = point(object, "finished");
    let start_time = point_time(started.as_ref());
    let finish_time = point_time(finished.as_ref());
    let start_gap = point_gap(started.as_ref());
    let finish_gap = point_gap(finished.as_ref());
    for (key, point) in [("started", start_time), ("finished", finish_time)] {
        if let Some(point) = point {
            require_local(object, key, &point.process_id, record);
        }
    }
    if start_gap == NOT_REACHED && finish_time.is_some() {
        object.fail(
            "finished",
            format_args!("verification resolved without reaching the phase"),
        );
    }
    if outcome == "valid" && (start_gap == NOT_REACHED || finish_gap == NOT_REACHED)
        || outcome == NOT_REACHED && (start_gap != NOT_REACHED || finish_gap != NOT_REACHED)
    {
        object.fail(
            "outcome",
            format_args!("verification outcome conflicts with timing gaps"),
        );
    }
    require_order(object, "finished", &[start_time, finish_time, occurred]);

    let counts_coverage = object.enumeration(
        "counts_coverage",
        true,
        &["complete", "partial", NOT_EXPOSED, NOT_REACHED],
    );
    let input_signatures = count_or_gap(object, "input_signatures");
    let fresh_verifications = count_or_gap(object, "fresh_verifications");
    let cache_hits = count_or_gap(object, "cache_hits");
    let fresh = number(fresh_verifications.as_ref());
    let cached = number(cache_hits.as_ref());
    let compatible_coverage = match counts_coverage.as_str() {
        "complete" => fresh.is_some() && cached.is_some(),
        "partial" => fresh.is_some() || cached.is_some(),
        NOT_EXPOSED | NOT_REACHED => {
            counter_gap(fresh_verifications.as_ref()) == counts_coverage
                && counter_gap(cache_hits.as_ref()) == counts_coverage
        }
        _ => false,
    };
    if !compatible_coverage || (outcome == NOT_REACHED) != (counts_coverage == NOT_REACHED) {
        object.fail(
            "counts_coverage",
            format_args!("must match the outcome and observed counters"),
        );
    }
    if let Some(input) = number(input_signatures.as_ref()) {
        let accounted = fresh.unwrap_or(0) + cached.unwrap_or(0);
        if accounted > input || (outcome == "valid" && counts_coverage == "complete" && accounted != input) {
            object.fail(
                "input_signatures",
                format_args!("block signature count conflicts with observed counters"),
            );
        }
    }
    let error_type = error_type(object, matches!(outcome.as_str(), "invalid" | "failed"), &reason);
    BlockVerification {
        envelope: Some(record.envelope.clone()),
        attempt: local_attempt(object, record),
        slot: object.uint("slot", true, 0),
        block_root: root_or_gap(object, "block_root"),
        cl_processing: ref_or_gap(object, "cl_processing"),
        closed,
        outcome,
        reason,
        started,
        finished,
        counts_coverage,
        input_signatures,
        fresh_verifications,
        cache_hits,
        error_type,
    }
}
