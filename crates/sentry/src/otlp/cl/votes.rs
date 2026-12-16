use std::collections::HashSet;

use opentelemetry_proto::tonic::common::v1::any_value::Value;
use xatu_proto::{
    pbjson_types::{BoolValue, UInt32Value},
    xatu::telemetry::cl::{
        AttestationRotatingSampling, AttestationSubscription, Context, Coverage, Message, Object as ClObject,
        VoteSlotSampling,
    },
};

use super::events::{
    BEACON_BLOCK, ENVELOPE, MISSING_KEY, NOT_EXPOSED, OBJECT_KINDS, occurred_at, root_or_missing, time_of,
    uint64_decimal,
};
use crate::otlp::{
    decode::{FORK_DIGEST, Object, ROOT},
    record::{Record, SCHEMA_VERSION_06},
};

pub(super) const PTC: &str = "payload_attestation_message";
pub(super) const ATTESTATION: &str = "single_attestation";
pub(super) const NATIVE_ID: &str = "gossip_id";
pub(super) const RECEIVE_SOURCES: &[&str] = &["gossip", "rpc"];

const MAX_POSITIONS: u32 = 64;
const MAX_SUBNETS: u32 = 64;
const SIGNED_ROOT: &str = "signed_vote_root";
const FORK_FIELD: &str = "fork_digest";
const SLOT_POSITIONS: &str = "slot_positions";
const SLOTS_PER_EPOCH: &str = "slots_per_epoch";
const SLOTS_SAMPLED: &str = "slots_sampled";
const SNAPSHOT: &str = "snapshot";
const WIRE06_OBJECT_KINDS: &[&str] = &[BEACON_BLOCK, ENVELOPE, PTC, ATTESTATION];

pub(super) fn is_vote(kind: &str) -> bool {
    matches!(kind, PTC | ATTESTATION)
}

pub(super) fn object_kinds(r: &Record<'_>) -> &'static [&'static str] {
    if r.envelope.schema_version == SCHEMA_VERSION_06 {
        WIRE06_OBJECT_KINDS
    } else {
        OBJECT_KINDS
    }
}

pub(super) fn receipt_coverage(o: &Object<'_>, c: &mut Coverage) {
    c.receipt_identity = o.enumeration("receipt_identity", true, &[NATIVE_ID, SIGNED_ROOT, NOT_EXPOSED]);
    let exposed = c.receipt.as_ref().is_some_and(|hook| hook.status == "available");
    let has_sources = !c.receive_sources.is_empty();
    if exposed != has_sources || has_sources == (c.receipt_identity == NOT_EXPOSED) {
        o.fail(
            "receive_sources",
            format_args!("receipt hook, identity and receive sources must agree"),
        );
    }
}

fn slots_per_epoch(o: &Object<'_>) -> Option<UInt32Value> {
    let length = o.uint(SLOTS_PER_EPOCH, true, 1)?;
    if length.value > u64::from(MAX_POSITIONS) {
        o.fail(SLOTS_PER_EPOCH, format_args!("want at most {MAX_POSITIONS}"));
        return None;
    }
    Some(UInt32Value {
        value: length.value as u32,
    })
}

fn positions(o: &Object<'_>, key: &str, bound: u32, min: usize, max: usize) -> Vec<u32> {
    let (values, _) = o.list(key, true);
    if !(min..=max).contains(&values.len()) {
        o.fail(key, format_args!("want {min} to {max} entries"));
        return Vec::new();
    }
    let mut result = Vec::with_capacity(values.len());
    let mut seen = HashSet::with_capacity(values.len());
    for (i, v) in values.iter().enumerate() {
        let path = format!("{}.{i}", o.path(key));
        let Some(n) = o.decoder().uint_value(&path, Some(v)) else {
            return Vec::new();
        };
        if n.value >= u64::from(bound) {
            o.decoder()
                .fail(&path, format_args!("want a position below {bound}"));
            return Vec::new();
        }
        let n = n.value as u32;
        if !seen.insert(n) {
            o.decoder().fail(&path, format_args!("duplicate position {n}"));
            return Vec::new();
        }
        result.push(n);
    }
    result
}

fn explicit_policy(o: &Object<'_>, slots_per_epoch: Option<UInt32Value>) -> VoteSlotSampling {
    let bound = slots_per_epoch
        .as_ref()
        .map_or(MAX_POSITIONS, |length| length.value);
    let slot_positions = positions(o, SLOT_POSITIONS, bound, 1, MAX_POSITIONS as usize);
    if slot_positions.windows(2).any(|pair| pair[0] >= pair[1]) {
        o.fail(
            SLOT_POSITIONS,
            format_args!("positions must be in increasing order"),
        );
    }
    VoteSlotSampling {
        slots_per_epoch,
        slot_positions,
    }
}

pub(super) fn ptc_sampling(o: &Object<'_>) -> Option<VoteSlotSampling> {
    let policy = o.object("ptc_sampling", false)?;
    let result = explicit_policy(&policy, slots_per_epoch(&policy));
    policy.done();
    Some(result)
}

pub(super) fn attestation_policy(o: &Object<'_>, c: &mut Context) {
    let Some(policy) = o.object("attestation_sampling", true) else {
        return;
    };
    let slots_per_epoch = slots_per_epoch(&policy);
    if policy.has(SLOTS_SAMPLED) || policy.has("seed") {
        let slots_sampled = policy.uint(SLOTS_SAMPLED, true, 1).and_then(|count| {
            if ![1, 2, 4, 8].contains(&count.value) {
                policy.fail(SLOTS_SAMPLED, format_args!("want 1, 2, 4 or 8"));
                return None;
            }
            if slots_per_epoch
                .as_ref()
                .is_some_and(|length| u64::from(length.value) % count.value != 0)
            {
                policy.fail(
                    SLOTS_SAMPLED,
                    format_args!("sample count must divide slots per epoch"),
                );
            }
            Some(UInt32Value {
                value: count.value as u32,
            })
        });
        c.attestation_rotating_sampling = Some(AttestationRotatingSampling {
            slots_per_epoch,
            slots_sampled,
            seed: policy.matching("seed", true, &ROOT),
        });
    } else {
        c.attestation_sampling = Some(explicit_policy(&policy, slots_per_epoch));
    }
    policy.done();
}

pub(super) fn object(
    o: &Object<'_>,
    kind: &str,
    message: Option<&Message>,
    received: bool,
) -> Option<ClObject> {
    let obj = o.object("object", true)?;
    obj.enumeration("kind", true, &[kind]);
    let native = message.is_some_and(|m| !m.gossip_id.is_empty());
    let digest = if received || native || !missing(&obj, FORK_FIELD) {
        obj.matching(FORK_FIELD, true, &FORK_DIGEST)
    } else {
        String::new()
    };
    let mut result = ClObject {
        fork_digest: digest,
        signed_vote_root: root_or_missing(&obj, SIGNED_ROOT),
        slot: obj.uint("slot", true, 0),
        beacon_block_root: obj.matching("beacon_block_root", true, &ROOT),
        ..Default::default()
    };
    if received && !native && result.signed_vote_root.is_empty() {
        obj.fail(
            SIGNED_ROOT,
            format_args!("a vote receipt needs a native ID or signed vote root"),
        );
    }
    if kind == PTC {
        result.validator_index = uint64_decimal(&obj, "validator_index");
        result.payload_present = obj.boolean("payload_present").map(|value| BoolValue { value });
        result.blob_data_available = obj
            .boolean("blob_data_available")
            .map(|value| BoolValue { value });
    } else {
        result.committee_index = uint64_decimal(&obj, "committee_index");
        result.attester_index = uint64_decimal(&obj, "attester_index");
    }
    obj.done();
    Some(result)
}

fn missing(o: &Object<'_>, key: &str) -> bool {
    if !matches!(
        o.value(key, true).and_then(|v| v.value.as_ref()),
        Some(Value::KvlistValue(_))
    ) {
        return false;
    }
    if let Some(m) = o.object(key, true) {
        m.enumeration(MISSING_KEY, true, &[NOT_EXPOSED]);
        m.done();
    }
    true
}

pub(super) fn attestation_subnet(o: &Object<'_>) -> Option<UInt32Value> {
    if missing(o, "attestation_subnet") {
        return None;
    }
    let n = o.uint("attestation_subnet", true, 0)?;
    if n.value >= u64::from(MAX_SUBNETS) {
        o.fail("attestation_subnet", format_args!("subnet out of range"));
        return None;
    }
    Some(UInt32Value {
        value: n.value as u32,
    })
}

pub(super) fn attestation_subscription(o: &Object<'_>, r: &Record<'_>) -> (AttestationSubscription, String) {
    let operation = o.enumeration("operation", true, &[SNAPSHOT, "subscribe", "unsubscribe"]);
    let (min, max) = if operation == SNAPSHOT {
        (0, MAX_SUBNETS as usize)
    } else {
        (1, 1)
    };
    let subnets = positions(o, "subnets", MAX_SUBNETS, min, max);
    let result = AttestationSubscription {
        envelope: Some(r.envelope.clone()),
        fork_digest: o.matching(FORK_FIELD, true, &FORK_DIGEST),
        subscription_seq: o.uint("subscription_seq", true, 0),
        operation,
        subnets,
        observed: time_of(o, r, "observed"),
    };
    if result.subscription_seq.as_ref().is_some_and(|seq| seq.value == 0) && result.operation != SNAPSHOT {
        o.fail(
            "operation",
            format_args!("subscription history starts with a snapshot"),
        );
    }
    occurred_at(o, r, result.observed.as_ref());
    (result, String::new())
}
