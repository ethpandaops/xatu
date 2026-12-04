use xatu_proto::xatu::telemetry::pq::{
    AggregateProcessed, AggregatePublished, AggregateReceived, AggregateTraffic, Claims, Concurrency,
    Context, Credited, DutyCompleted, DutyScheduled, Hooks, MessageList, OperationAdmitted,
    OperationCompleted, ReceiptHook, RefList, SlotClaims, SlotClaimsList, TrafficBucket, ValidationBatch,
};

use super::{
    SCHEMA_VERSION_04,
    types::{
        REASONS, VERIFY_SCOPES, json_object, message, message_fields, metadata, point, point_time, ref_list,
        reference, submission_concurrency, time_of, traffic_counts, traffic_scope, val, workload,
    },
    wire05, wire06,
};
use crate::otlp::{
    decode::{Object, ROOT, quote},
    record::{Record, SCHEMA_VERSION_06},
};

const TRAFFIC_BUCKETS: usize = 10;

pub(super) fn context(o: &Object<'_>, r: &Record<'_>) -> Context {
    let legacy = r.envelope.schema_version != SCHEMA_VERSION_06;
    let mut c = Context {
        envelope: Some(r.envelope.clone()),
        network: o.string("network", true),
        genesis_root: o.matching("genesis_root", true, &ROOT),
        genesis_unix_ns: o.unix_nano("genesis_unix_ns", true),
        slot_ns: o.decimal("slot_ns", true),
        client_commit: o.string("client_commit", true),
        prover_revision: o.string("prover_revision", false),
        proof_parameters: json_object(o, "proof_parameters"),
        hardware_ref: o.string("hardware_ref", true),
        metrics_node_ref: o.string("metrics_node_ref", true),
        effective_prover_threads: o.uint("effective_prover_threads", false, 1),
        schedule_ref: o.string("schedule_ref", true),
        gossip_id_algorithm: if legacy {
            o.string("gossip_id_algorithm", true)
        } else {
            String::new()
        },
        instrumentation_revision: o.string("instrumentation_revision", true),
        hooks: hooks(o, legacy),
        aggregate_transports: if legacy {
            None
        } else {
            wire06::aggregate_transports(o)
        },
        unavailable: Vec::new(),
    };
    let (values, _) = o.list("unavailable", true);
    for (i, v) in values.iter().enumerate() {
        let path = format!("{}.{i}", o.path("unavailable"));
        let s = o.decoder().string_value(&path, Some(v));
        match s.as_str() {
            "effective_prover_threads" | "prover_revision" | "proof_parameters" => c.unavailable.push(s),
            _ => o.decoder().fail(
                &path,
                format_args!("{} is not a context field that can be unavailable", quote(&s)),
            ),
        }
    }
    if !legacy {
        for (field, present) in [
            ("effective_prover_threads", c.effective_prover_threads.is_some()),
            ("prover_revision", !c.prover_revision.is_empty()),
            ("proof_parameters", c.proof_parameters.is_some()),
        ] {
            if !present && !c.unavailable.iter().any(|unavailable| unavailable == field) {
                o.fail("unavailable", format_args!("missing {field} must be declared"));
            }
        }
    }
    c
}

fn hooks(o: &Object<'_>, legacy: bool) -> Option<Hooks> {
    let h = o.object("hooks", true)?;
    let mut result = Hooks {
        receipt: None,
        validation_start: h.string("validation_start", true),
        validation_finish: h.string("validation_finish", true),
        usable: h.string("usable", true),
        publish: if legacy {
            h.string("publish", true)
        } else {
            String::new()
        },
        backend_start: h.string("backend_start", true),
        backend_finish: h.string("backend_finish", true),
        backend_scope: h.string("backend_scope", true),
        caller_scope: h.string("caller_scope", true),
        proof_verify_scope: h.string("proof_verify_scope", true),
        validation_batching: h.enumeration(
            "validation_batching",
            true,
            &["individual", "shared_batch", "mixed", "not_applicable", "unknown"],
        ),
        validation_batch: h.string("validation_batch", true),
    };
    if legacy {
        result.receipt = receipt_hook(&h);
    }
    h.done();
    Some(result)
}

pub(super) fn receipt_hook(o: &Object<'_>) -> Option<ReceiptHook> {
    let receipt = o.object("receipt", true)?;
    let order = &["before", "after", "unknown"];
    let hook = ReceiptHook {
        code_location: receipt.string("code_location", true),
        decompression: receipt.enumeration("decompression", true, order),
        deduplication: receipt.enumeration("deduplication", true, order),
    };
    receipt.done();
    Some(hook)
}

pub(super) fn aggregate_received(o: &Object<'_>, r: &Record<'_>) -> AggregateReceived {
    let mut e = AggregateReceived {
        envelope: Some(r.envelope.clone()),
        message: message(o, "message", false, r),
        attempt: reference(o, "attempt", true),
        received: time_of(o, "received", true),
        ..Default::default()
    };
    if r.envelope.schema_version == SCHEMA_VERSION_06 {
        wire06::complete_receive(o, r, &mut e);
    }
    e
}

pub(super) fn aggregate_processed(o: &Object<'_>, r: &Record<'_>) -> AggregateProcessed {
    if r.envelope.schema_version != SCHEMA_VERSION_04 {
        return wire05::aggregate_processed(o, r);
    }
    let mut e = AggregateProcessed {
        envelope: Some(r.envelope.clone()),
        message: message(o, "message", false, r),
        attempt: reference(o, "attempt", true),
        receipt_attempt: reference(o, "receipt_attempt", true),
        queued: point(o, "queued", true),
        started: point(o, "started", true),
        finished: point(o, "finished", true),
        usable: point(o, "usable", true),
        validation_outcome: o.enumeration(
            "validation_outcome",
            true,
            &[
                "accepted",
                "rejected",
                "ignored",
                "deferred",
                "error",
                "dropped",
                "expired",
                "cancelled",
            ],
        ),
        pool_outcome: o.enumeration(
            "pool_outcome",
            true,
            &[
                "inserted",
                "already_available",
                "not_inserted",
                "not_applicable",
                "error",
            ],
        ),
        reason: o.enumeration("reason", true, REASONS),
        batch: reference(o, "batch", false),
        proof_verify_ns: o.decimal("proof_verify_ns", false),
        terminal_stage: o.enumeration(
            "terminal_stage",
            true,
            &["decode", "precheck", "queue", "validation", "pool"],
        ),
        proof_verify_scope: o.enumeration("proof_verify_scope", false, VERIFY_SCOPES),
        ..Default::default()
    };
    (e.metadata_status, e.vote, e.sizes) = metadata(o);
    e
}

pub(super) fn aggregate_published(o: &Object<'_>, r: &Record<'_>) -> AggregatePublished {
    let mut e = AggregatePublished {
        envelope: Some(r.envelope.clone()),
        message: message(o, "message", true, r),
        publication: reference(o, "publication", true),
        requested: time_of(o, "requested", true),
        returned: point(o, "returned", true),
        outcome: o.enumeration("outcome", true, &["accepted", "failed", "unknown"]),
        reason: o.enumeration("reason", true, REASONS),
        operation: reference(o, "operation", false),
        duty: reference(o, "duty", false),
        duty_revision: o.uint("duty_revision", false, 0),
        handoff: point(o, "handoff", false),
        recipient_count: o.uint("recipient_count", false, 0),
        ..Default::default()
    };
    (e.metadata_status, e.vote, e.sizes) = metadata(o);
    e
}

pub(super) fn validation_batch(o: &Object<'_>, r: &Record<'_>) -> ValidationBatch {
    let mut e = ValidationBatch {
        envelope: Some(r.envelope.clone()),
        batch: reference(o, "batch", true),
        queued: point(o, "queued", true),
        started: point(o, "started", true),
        finished: point(o, "finished", true),
        member_count: o.uint("member_count", true, 1),
        outcome: o.enumeration("outcome", true, &["completed", "failed", "cancelled"]),
        proof_verify_ns: o.decimal("proof_verify_ns", false),
        proof_verify_scope: o.enumeration("proof_verify_scope", false, VERIFY_SCOPES),
        ..Default::default()
    };
    e.members = ref_list(o, "members", true).0;
    e
}

pub(super) fn operation_admitted(o: &Object<'_>, r: &Record<'_>) -> OperationAdmitted {
    let a = OperationAdmitted {
        envelope: Some(r.envelope.clone()),
        operation: reference(o, "operation", true),
        duty: reference(o, "duty", false),
        duty_revision: o.uint("duty_revision", false, 0),
        workload: workload(o, "workload"),
        queued: time_of(o, "queued", true),
        submission_concurrency: submission_concurrency(o, "submission_concurrency"),
    };
    if r.envelope.schema_version != SCHEMA_VERSION_04 {
        wire05::check_operation(o, a.workload.as_ref(), a.duty.as_ref(), a.duty_revision.as_ref());
    }
    a
}

pub(super) fn operation_completed(o: &Object<'_>, r: &Record<'_>) -> OperationCompleted {
    let mut e = OperationCompleted {
        envelope: Some(r.envelope.clone()),
        operation: reference(o, "operation", true),
        duty: reference(o, "duty", false),
        duty_revision: o.uint("duty_revision", false, 0),
        workload: workload(o, "workload"),
        queued: time_of(o, "queued", true),
        started: point(o, "started", true),
        backend_finished: point(o, "backend_finished", true),
        ready: point(o, "ready", true),
        terminal: time_of(o, "terminal", true),
        timing_scope: o.enumeration("timing_scope", true, &["backend", "rpc", "caller"]),
        rpc_started: point(o, "rpc_started", false),
        rpc_finished: point(o, "rpc_finished", false),
        outcome: o.enumeration(
            "outcome",
            true,
            &["success", "failed", "expired", "cancelled", "discarded_late"],
        ),
        reason: o.enumeration("reason", true, REASONS),
        output_proof_bytes: o.uint("output_proof_bytes", false, 0),
        caller_started: point(o, "caller_started", false),
        caller_finished: point(o, "caller_finished", false),
        worker_started: point(o, "worker_started", false),
        ready_kind: o.enumeration(
            "ready_kind",
            false,
            &["committee", "intermediate", "proposal", "reusable"],
        ),
        plan_ready: point(o, "plan_ready", false),
        submission_concurrency: submission_concurrency(o, "submission_concurrency"),
        ..Default::default()
    };
    if let Some(c) = o.object("claims", false) {
        e.claims = Some(Claims {
            input_sum: c.uint("input_sum", false, 0),
            input_unique: c.uint("input_unique", false, 0),
            baseline_unique: c.uint("baseline_unique", false, 0),
            output_unique: c.uint("output_unique", false, 0),
            added_unique: c.uint("added_unique", false, 0),
        });
        c.done();
    }
    if let Some(c) = o.object("credited", false) {
        e.credited = Some(Credited {
            parent_root: c.matching("parent_root", true, &ROOT),
            state_root: c.matching("state_root", true, &ROOT),
            definition: c.string("definition", true),
            unit: c.string("unit", true),
            baseline: c.uint("baseline", true, 0),
            output: c.uint("output", true, 0),
        });
        c.done();
    }
    if let Some(c) = o.object("concurrency", false) {
        e.concurrency = Some(Concurrency {
            active_jobs_including_self: c.uint("active_jobs_including_self", false, 0),
            queued_jobs_excluding_self: c.uint("queued_jobs_excluding_self", false, 0),
            pool: c.string("pool", true),
        });
        c.done();
    }
    if r.envelope.schema_version != SCHEMA_VERSION_04 {
        wire05::check_operation(o, e.workload.as_ref(), e.duty.as_ref(), e.duty_revision.as_ref());
        wire05::check_completed(o, &e);
    }
    e
}

pub(super) fn duty_scheduled(o: &Object<'_>, r: &Record<'_>) -> DutyScheduled {
    let mut e = DutyScheduled {
        envelope: Some(r.envelope.clone()),
        duty: reference(o, "duty", true),
        revision: o.uint("revision", true, 0),
        kind: o.enumeration("kind", true, &["committee", "proposal"]),
        slot: o.uint("slot", true, 0),
        known: time_of(o, "known", true),
        ..Default::default()
    };
    let committee = e.kind == "committee";
    e.scheduled_publish_unix_ns = o.unix_nano("scheduled_publish_unix_ns", true);
    e.collection_unix_ns = o.unix_nano("collection_unix_ns", committee);
    e.committee_index = o.uint("committee_index", committee, 0);
    e.committee_members = o.uint("committee_members", committee, 1);
    e.committees_per_slot = o.uint("committees_per_slot", committee, 1);
    e.aggregator_position = o.uint("aggregator_position", false, 0);
    e
}

pub(super) fn duty_completed(o: &Object<'_>, r: &Record<'_>) -> DutyCompleted {
    let mut e = DutyCompleted {
        envelope: Some(r.envelope.clone()),
        duty: reference(o, "duty", true),
        revision: o.uint("revision", true, 0),
        kind: o.enumeration("kind", true, &["committee", "proposal"]),
        slot: o.uint("slot", true, 0),
        terminal: time_of(o, "terminal", true),
        outcome: o.enumeration(
            "outcome",
            true,
            &[
                "published",
                "suppressed",
                "no_inputs",
                "empty",
                "unavailable",
                "failed",
                "cancelled",
                "superseded",
                "missed_deadline",
            ],
        ),
        reason: o.enumeration("reason", true, REASONS),
        collection_closed: point(o, "collection_closed", false),
        available_signers: o.uint("available_signers", false, 0),
        selected_signers: o.uint("selected_signers", false, 0),
        selection_time: point(o, "selection_time", false),
        parent_root: o.matching("parent_root", false, &ROOT),
        publication: reference(o, "publication", false),
        published_at: point(o, "published_at", false),
        attestation_records: o.uint("attestation_records", false, 0),
        ..Default::default()
    };

    if e.outcome == "missed_deadline" {
        e.deadline_unix_ns = o.unix_nano("deadline_unix_ns", true);
        if e.reason != "deadline" {
            o.fail("reason", format_args!("missed_deadline requires deadline"));
        }
        if o.has("published_at") || o.has("publication") {
            o.fail(
                "outcome",
                format_args!("abandoned duty cannot have a publication"),
            );
        }
    }
    if e.kind == "committee" && !o.has("collection_closed") {
        o.fail("collection_closed", format_args!("required for committee duty"));
    }
    if e.kind == "proposal" {
        for key in ["selection_time", "selected_operations", "reused_messages"] {
            if !o.has(key) {
                o.fail(key, format_args!("required for proposal duty"));
            }
        }
    }
    if e.outcome == "published" && point_time(e.published_at.as_ref()).is_none() {
        o.fail(
            "published_at",
            format_args!("published duty requires an observed publication time"),
        );
    }

    let (refs, present) = ref_list(o, "selected_operations", false);
    if present {
        e.selected_operations = Some(RefList { refs });
    }
    let (values, present) = o.list("reused_messages", false);
    if present {
        let messages = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let m = o
                    .decoder()
                    .object_value(format!("{}.{i}", o.path("reused_messages")), Some(v));
                message_fields(&m, false, r.envelope.schema_version == SCHEMA_VERSION_06)
            })
            .collect();
        e.reused_messages = Some(MessageList { messages });
    }
    let (values, present) = o.list("claims_by_slot", false);
    if present {
        let slot_claims = values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let c = o
                    .decoder()
                    .object_value(format!("{}.{i}", o.path("claims_by_slot")), Some(v));
                let claims = SlotClaims {
                    slot: c.uint("slot", true, 0),
                    claims: c.uint("claims", true, 0),
                };
                c.done();
                claims
            })
            .collect();
        e.claims_by_slot = Some(SlotClaimsList { slot_claims });
    }
    e
}

pub(super) fn aggregate_traffic(o: &Object<'_>, r: &Record<'_>) -> AggregateTraffic {
    let mut e = AggregateTraffic {
        envelope: Some(r.envelope.clone()),
        topic: o.string("topic", true),
        window_start: time_of(o, "window_start", true),
        bucket_ns: o.decimal("bucket_ns", true),
        rx_scope: traffic_scope(o, "rx_scope", "all_received_copies"),
        tx_scope: traffic_scope(o, "tx_scope", "per_recipient"),
        buckets: Vec::new(),
    };
    if e.bucket_ns.is_some() && val(e.bucket_ns.as_ref()) != 100_000_000 {
        o.fail("bucket_ns", format_args!("must be 100000000"));
    }
    let (values, _) = o.list("buckets", true);
    if values.len() != TRAFFIC_BUCKETS {
        o.fail(
            "buckets",
            format_args!("want {TRAFFIC_BUCKETS} buckets, got {}", values.len()),
        );
    }
    for (i, v) in values.iter().enumerate() {
        let b = o
            .decoder()
            .object_value(format!("{}.{i}", o.path("buckets")), Some(v));
        e.buckets.push(TrafficBucket {
            rx: traffic_counts(&b, "rx"),
            tx: traffic_counts(&b, "tx"),
        });
        b.done();
    }
    e
}
