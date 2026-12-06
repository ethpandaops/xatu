use xatu_proto::{
    pbjson_types::{UInt32Value, UInt64Value},
    xatu::telemetry::cl::{
        ProtocolIo, ProtocolIoCategory, ProtocolIoDirection, ProtocolIoObjectBounds, ProtocolIoObjectKind,
        ProtocolIoTopicResolution, TrafficCapability,
    },
};

use super::bandwidth::{STATUSES, capability_fields, check_hook_text, rpc_hook};
use crate::otlp::decode::Object;

pub(super) const PROTOCOLS: &[&str] = &["gossipsub", "waggle"];
pub(super) const DIRECTIONS: &[&str] = &["receive", "transmit"];
pub(super) const OBJECT_KINDS: &[&str] = &[
    "aggregate",
    "ptc",
    "attestation",
    "beacon_block",
    "execution_payload_envelope",
    "data_column_full",
    "data_column_partial",
];
const CATEGORIES: &[&str] = &[
    "attestation",
    "aggregate",
    "beacon_block",
    "execution_payload_envelope",
    "data_availability",
    "other_cl_gossip",
    "ptc",
    "proposer_preferences",
];
pub(super) fn coverage(o: &Object<'_>) -> Option<ProtocolIo> {
    let map = o.object("protocol_io", false)?;
    if map.keys().is_empty() {
        map.fail("", format_args!("want at least one protocol"));
    }
    let mut result = ProtocolIo::default();
    for protocol in PROTOCOLS {
        let Some(p) = map.object(protocol, false) else {
            continue;
        };
        let ids = negotiated_ids(&p, protocol);
        match *protocol {
            "gossipsub" => result.gossipsub_negotiated_ids = ids,
            _ => result.waggle_negotiated_ids = ids,
        }
        for (field, direction) in [("rx", "receive"), ("tx", "transmit")] {
            if let Some(d) = p.object(field, false) {
                read_direction(&mut result, &d, protocol, direction);
            }
        }
        p.done();
    }
    map.done();
    Some(result)
}

fn negotiated_ids(p: &Object<'_>, protocol: &str) -> Vec<String> {
    let allowed: &[&str] = if protocol == "gossipsub" {
        &[
            "/meshsub/1.0.0",
            "/meshsub/1.1.0",
            "/meshsub/1.2.0",
            "/meshsub/1.3.0",
        ]
    } else {
        &["/waggle/1.0"]
    };
    let (ids, _) = p.list("negotiated_ids", true);
    if !(1..=allowed.len()).contains(&ids.len()) {
        p.fail("negotiated_ids", format_args!("invalid number of negotiated IDs"));
        return Vec::new();
    }
    let mut result = Vec::with_capacity(ids.len());
    for (index, id) in ids.iter().enumerate() {
        let path = p.path(&format!("negotiated_ids.{index}"));
        let id = p.decoder().string_value(&path, Some(id));
        if !allowed.contains(&id.as_str()) || result.contains(&id) {
            p.decoder()
                .fail(&path, format_args!("unsupported or duplicate negotiated ID"));
        }
        result.push(id);
    }
    result
}

fn read_direction(result: &mut ProtocolIo, d: &Object<'_>, protocol: &str, direction: &str) {
    let total = read_capability(d, "total", |_, _| {});
    let total_status = total.as_ref().map_or("", |capability| capability.status.as_str());
    let partition = read_capability(d, "partition", |p, capability| {
        let observed = capability.status == "observed";
        if observed && total_status != "observed" {
            p.fail(
                "status",
                format_args!("observed partition requires observed total"),
            );
        }
        read_categories(&mut result.categories, p, protocol, direction, observed);
    });
    let id_topic_resolution = read_topic_resolution(d, protocol);
    let objects = read_objects(
        &mut result.object_kinds,
        d,
        protocol,
        direction,
        total_status,
        id_topic_resolution.is_some(),
    );
    if d.keys().is_empty() {
        d.fail("", format_args!("direction declares no capabilities"));
    }
    d.done();
    result.directions.push(ProtocolIoDirection {
        protocol: protocol.into(),
        direction: direction.into(),
        total,
        partition,
        id_topic_resolution,
        objects,
    });
}

fn read_capability(
    d: &Object<'_>,
    field: &str,
    extra: impl FnOnce(&Object<'_>, &TrafficCapability),
) -> Option<TrafficCapability> {
    let o = d.object(field, false)?;
    let capability = capability_fields(&o);
    check_hook_text(d, field, &capability.hook, &capability.dispatch_before_hook);
    extra(&o, &capability);
    o.done();
    Some(capability)
}

fn read_categories(
    categories: &mut Vec<ProtocolIoCategory>,
    p: &Object<'_>,
    protocol: &str,
    direction: &str,
    partition_observed: bool,
) {
    let Some(c) = p.object("categories", false) else {
        return;
    };
    if c.keys().is_empty() {
        p.fail("categories", format_args!("want at least one category"));
    }
    for category in CATEGORIES {
        if !c.has(category) {
            continue;
        }
        let status = c.enumeration(category, true, STATUSES);
        if protocol == "waggle" && *category != "aggregate" {
            c.fail(category, format_args!("unsupported Waggle topic category"));
        }
        if !partition_observed && status == "observed" {
            c.fail(
                category,
                format_args!("observed category requires observed partition"),
            );
        }
        categories.push(ProtocolIoCategory {
            protocol: protocol.into(),
            direction: direction.into(),
            category: (*category).into(),
            status,
        });
    }
    c.done();
}

fn read_topic_resolution(d: &Object<'_>, protocol: &str) -> Option<ProtocolIoTopicResolution> {
    let r = d.object("id_topic_resolution", false)?;
    if protocol != "gossipsub" {
        d.fail(
            "id_topic_resolution",
            format_args!("topic resolution requires GossipSub"),
        );
    }
    let resolver = ProtocolIoTopicResolution {
        max_entries: bounded_uint(&r, "max_entries", true, 1, 1_048_576),
        max_age_ns: positive_nanos(&r, "max_age_ns", true),
        evidence: bounded_text(&r, "evidence"),
    };
    r.done();
    Some(resolver)
}

fn read_objects(
    kinds: &mut Vec<ProtocolIoObjectKind>,
    d: &Object<'_>,
    protocol: &str,
    direction: &str,
    total_status: &str,
    has_resolver: bool,
) -> Option<ProtocolIoObjectBounds> {
    let objects = d.object("objects", false)?;
    let first_kind = kinds.len();
    let observed = if let Some(entries) = objects.object("kinds", true) {
        read_kinds(kinds, &entries, protocol, direction)
    } else {
        false
    };
    if observed && total_status == "not_applicable" {
        d.fail(
            "objects",
            format_args!("observed objects on an inactive direction"),
        );
    }
    if !has_resolver
        && kinds[first_kind..]
            .iter()
            .any(|kind| kind.reference_control == "observed")
    {
        d.fail(
            "objects",
            format_args!("observed reference control requires bounded topic resolution"),
        );
    }
    let bounds = ProtocolIoObjectBounds {
        hook: (observed || objects.has("hook"))
            .then(|| rpc_hook(&objects, "hook"))
            .flatten(),
        followup_ns: capture_duration(&objects, "followup_ns", observed),
        max_window_ns: capture_duration(&objects, "max_window_ns", observed),
        max_rows_per_window: bounded_uint(&objects, "max_rows_per_window", observed, 1, 65_536),
        max_pending_windows: bounded_uint(&objects, "max_pending_windows", observed, 1, 64),
    };
    objects.done();
    Some(bounds)
}

fn read_kinds(
    kinds: &mut Vec<ProtocolIoObjectKind>,
    o: &Object<'_>,
    protocol: &str,
    direction: &str,
) -> bool {
    let mut any_observed = false;
    if o.keys().is_empty() {
        o.fail("", format_args!("want at least one object kind"));
    }
    for kind in OBJECT_KINDS.iter().copied().chain(["proposer_preferences"]) {
        let Some(k) = o.object(kind, false) else {
            continue;
        };
        let owned_frames = k.enumeration("owned_frames", false, STATUSES);
        let reference_control = k.enumeration("reference_control", false, STATUSES);
        if owned_frames.is_empty() && reference_control.is_empty() {
            k.fail(
                "owned_frames",
                format_args!("want owned_frames or reference_control"),
            );
        }
        let observed = owned_frames == "observed" || reference_control == "observed";
        let id_rule = rule(&k, "id_rule", observed);
        let id_scope = k.enumeration("id_scope", observed, &["network", "process"]);
        if protocol == "waggle" {
            if kind != "aggregate" || reference_control == "observed" {
                o.fail(kind, format_args!("unsupported Waggle object coverage"));
            }
            if observed && id_rule != "woof-aggregate-id-v1" {
                k.fail(
                    "id_rule",
                    format_args!("Waggle object coverage requires woof-aggregate-id-v1"),
                );
            }
        } else if observed && id_rule == "woof-aggregate-id-v1" {
            k.fail("id_rule", format_args!("WOOF ID rule cannot identify GossipSub"));
        }
        k.done();
        any_observed |= observed;
        kinds.push(ProtocolIoObjectKind {
            protocol: protocol.into(),
            direction: direction.into(),
            kind: kind.into(),
            owned_frames,
            reference_control,
            id_rule,
            id_scope,
        });
    }
    o.done();
    any_observed
}

fn capture_duration(o: &Object<'_>, key: &str, observed: bool) -> Option<UInt64Value> {
    if observed {
        positive_nanos(o, key, true)
    } else {
        o.decimal(key, false)
    }
}

fn positive_nanos(o: &Object<'_>, key: &str, required: bool) -> Option<UInt64Value> {
    let value = o.unix_nano(key, required)?;
    if value.value == 0 {
        o.fail(key, format_args!("want positive nanoseconds"));
    }
    Some(value)
}

pub(super) fn bounded_uint(
    o: &Object<'_>,
    key: &str,
    required: bool,
    min: u64,
    max: u32,
) -> Option<UInt32Value> {
    let value = o.uint(key, required, min)?.value;
    if value > u64::from(max) {
        o.fail(key, format_args!("integer exceeds {max}"));
        return None;
    }
    Some(UInt32Value { value: value as u32 })
}

pub(super) fn bounded_text(o: &Object<'_>, key: &str) -> String {
    let text = o.string(key, true);
    if text.chars().count() > 256 {
        o.fail(key, format_args!("want at most 256 characters"));
    }
    text
}

pub(super) fn rule(o: &Object<'_>, key: &str, required: bool) -> String {
    let value = o.string(key, required);
    let lower_alnum = |b| matches!(b, b'a'..=b'z' | b'0'..=b'9');
    if !value.is_empty()
        && (value.len() > 64
            || !value.bytes().next().is_some_and(lower_alnum)
            || !value
                .bytes()
                .all(|b| lower_alnum(b) || matches!(b, b'.' | b'_' | b'-')))
    {
        o.fail(key, format_args!("invalid rule identifier"));
    }
    value
}
