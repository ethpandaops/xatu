use opentelemetry_proto::tonic::common::v1::any_value::Value;
use xatu_proto::{
    pbjson_types::Int64Value,
    xatu::telemetry::cl::{
        TrafficObjectAlias, TrafficObjectAmounts, TrafficObjectBatch, TrafficObjectBytes, TrafficObjectRow,
        TrafficObjectSeal,
    },
};

use super::protocol_bandwidth::{DIRECTIONS, OBJECT_KINDS, PROTOCOLS, bounded_text, bounded_uint, rule};
use crate::otlp::{
    decode::{HEX, Object, ROOT, variant},
    record::Record,
};

pub(super) fn convert(o: &Object<'_>, r: &Record<'_>) -> (TrafficObjectBytes, String) {
    let protocol = o.enumeration("protocol", true, PROTOCOLS);
    let direction = o.enumeration("direction", true, DIRECTIONS);
    let start = o.unix_nano("window_start_unix_ns", true);
    let end = o.unix_nano("window_end_unix_ns", true);
    let clock = o.unix_nano("clock_uncertain_since_unix_ns", false);
    let source_time = r.time_ns as u64;
    if let (Some(start), Some(end)) = (&start, &end) {
        if start.value == 0 || start.value >= end.value {
            o.fail(
                "window_start_unix_ns",
                format_args!("want a positive window with start before end"),
            );
        }
        if let Some(clock) = &clock {
            if clock.value > start.value.min(source_time) {
                o.fail(
                    "clock_uncertain_since_unix_ns",
                    format_args!("uncertainty must start at or before both window start and source time"),
                );
            }
        } else if end.value > source_time {
            o.fail(
                "window_end_unix_ns",
                format_args!("window ends after source time"),
            );
        }
    }

    let batch = o.object("batch", false).map(|b| batch(&b, &protocol));
    let seal = o.object("seal", false).map(|s| seal(&s, clock.is_some()));
    if batch.is_some() == seal.is_some() {
        o.fail("batch", format_args!("want exactly one of batch and seal"));
    }
    (
        TrafficObjectBytes {
            envelope: Some(r.envelope.clone()),
            protocol,
            direction,
            window_start_unix_ns: start,
            window_end_unix_ns: end,
            clock_uncertain_since_unix_ns: clock,
            batch,
            seal,
        },
        String::new(),
    )
}

fn batch(o: &Object<'_>, protocol: &str) -> TrafficObjectBatch {
    let index = bounded_uint(o, "index", true, 0, 65_535);
    let (rows, _) = o.list("rows", true);
    let mut result = TrafficObjectBatch {
        index,
        rows: Vec::new(),
    };
    if !(1..=64).contains(&rows.len()) {
        o.fail("rows", format_args!("want 1 to 64 object rows"));
        return result;
    }
    for (index, value) in rows.iter().enumerate() {
        let row = o
            .decoder()
            .object_value(o.path(&format!("rows.{index}")), Some(value));
        result.rows.push(object_row(&row, protocol));
    }
    o.done();
    result
}

fn object_row(o: &Object<'_>, protocol: &str) -> TrafficObjectRow {
    let kind = o.enumeration("kind", true, OBJECT_KINDS);
    let topic = o.string("topic", true);
    if !topic
        .strip_prefix('/')
        .is_some_and(|tail| (1..=255).contains(&tail.len()) && tail.bytes().all(|b| matches!(b, b'!'..=b'~')))
    {
        o.fail("topic", format_args!("invalid native topic"));
    }
    let native_id = o.matching("native_id", true, &HEX);
    let is_waggle = protocol == "waggle";
    if native_id.len() > 258 || (is_waggle && native_id.len() != 98) {
        o.fail("native_id", format_args!("invalid native ID length"));
    }
    if is_waggle && kind != "aggregate" {
        o.fail("kind", format_args!("unsupported Waggle object kind"));
    }
    let bytes = o.object("bytes", false).map(|b| amounts(&b, is_waggle));
    let alias = o.object("alias", false).map(|a| alias(&a, &kind, is_waggle));
    if bytes.is_none() && alias.is_none() {
        o.fail(
            "bytes",
            format_args!("object row needs bytes or a verified alias"),
        );
    }
    if is_waggle
        && let Some(alias) = &alias
        && let Some(slot) = &alias.slot
        && let Some(prefix) = native_id.get(2..18)
    {
        let mut native_slot = [0; 8];
        if hex::decode_to_slice(prefix, &mut native_slot).is_ok()
            && slot.value != u64::from_le_bytes(native_slot)
        {
            o.fail(
                "alias.slot",
                format_args!("WOOF alias slot does not match native ID"),
            );
        }
    }
    o.done();
    TrafficObjectRow {
        kind,
        topic,
        native_id,
        bytes,
        alias,
    }
}

fn amounts(o: &Object<'_>, is_waggle: bool) -> TrafficObjectAmounts {
    let data_bytes = nonnegative(o, "data_bytes", false);
    let control_bytes = nonnegative(o, "control_bytes", false);
    let framing_bytes = nonnegative(o, "framing_bytes", false);
    let reference_bytes = nonnegative(o, "reference_bytes", false);
    if data_bytes.is_some() != control_bytes.is_some() || data_bytes.is_some() != framing_bytes.is_some() {
        o.fail(
            "data_bytes",
            format_args!("owned-frame fields must occur together"),
        );
    }
    if is_waggle && reference_bytes.is_some() {
        o.fail(
            "reference_bytes",
            format_args!("standalone reference control requires GossipSub"),
        );
    }
    let total = [&data_bytes, &control_bytes, &framing_bytes, &reference_bytes]
        .into_iter()
        .filter_map(Option::as_ref)
        .try_fold(0i64, |sum, amount| sum.checked_add(amount.value));
    if total.is_none_or(|total| total <= 0) {
        o.fail(
            "",
            format_args!("byte sum must be positive and fit into a signed 64-bit integer"),
        );
    }
    o.done();
    TrafficObjectAmounts {
        data_bytes,
        control_bytes,
        framing_bytes,
        reference_bytes,
    }
}

fn alias(o: &Object<'_>, kind: &str, is_waggle: bool) -> TrafficObjectAlias {
    let rule = rule(o, "rule", true);
    let column_index = o.uint("column_index", false, 0);
    let is_column = matches!(kind, "data_column_full" | "data_column_partial");
    if (rule == "da-column-v1") != is_column || column_index.is_some() != is_column {
        o.fail(
            "rule",
            format_args!("DA aliases require da-column-v1 and a column index"),
        );
    }
    let evidence = o.enumeration(
        "evidence",
        true,
        &["verified_typed_object", "verified_native_binding"],
    );
    if (is_waggle || kind == "data_column_partial") && evidence != "verified_native_binding" {
        o.fail("evidence", format_args!("alias requires verified native binding"));
    }
    let alias = TrafficObjectAlias {
        rule,
        commitment: o.matching("commitment", true, &ROOT),
        slot: o.uint("slot", true, 0),
        column_index,
        provenance: bounded_text(o, "provenance"),
        evidence,
    };
    o.done();
    alias
}

fn seal(o: &Object<'_>, clock_uncertain: bool) -> TrafficObjectSeal {
    let result = TrafficObjectSeal {
        batch_count: bounded_uint(o, "batch_count", true, 0, 65_536),
        status: o.enumeration("status", true, &["complete", "partial"]),
        unresolved_bytes: nonnegative(o, "unresolved_bytes", true),
        capture_lost_bytes: nonnegative(o, "capture_lost_bytes", false),
    };
    if result.status == "complete" {
        if clock_uncertain {
            o.fail("status", format_args!("clock-uncertain seal must be partial"));
        }
        if result.capture_lost_bytes.as_ref().map(|n| n.value) != Some(0) {
            o.fail(
                "capture_lost_bytes",
                format_args!("complete seal requires known zero capture loss"),
            );
        }
    }
    o.done();
    result
}

fn nonnegative(o: &Object<'_>, key: &str, required: bool) -> Option<Int64Value> {
    let value = o.value(key, required)?;
    match variant(Some(value)) {
        Some(&Value::IntValue(value)) if value >= 0 => Some(Int64Value { value }),
        _ => {
            o.fail(key, format_args!("want a nonnegative signed 64-bit integer"));
            None
        }
    }
}
