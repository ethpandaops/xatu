#![expect(clippy::unnecessary_wraps, reason = "proto wrapper fields are optional")]

use xatu_proto::{
    Timestamp,
    pbjson_types::{BoolValue, FloatValue, Int64Value, StringValue, UInt32Value, UInt64Value},
};

pub(crate) fn sv(value: impl Into<String>) -> Option<StringValue> {
    Some(StringValue { value: value.into() })
}

pub(crate) fn u64v(value: u64) -> Option<UInt64Value> {
    Some(UInt64Value { value })
}

pub(crate) fn u32v(value: u32) -> Option<UInt32Value> {
    Some(UInt32Value { value })
}

pub(crate) fn i64v(value: i64) -> Option<Int64Value> {
    Some(Int64Value { value })
}

pub(crate) fn boolv(value: bool) -> Option<BoolValue> {
    Some(BoolValue { value })
}

pub(crate) fn f32v(value: f32) -> Option<FloatValue> {
    Some(FloatValue { value })
}

pub(crate) fn timestamp(ns: i128) -> Timestamp {
    Timestamp {
        seconds: ns.div_euclid(1_000_000_000) as i64,
        nanos: ns.rem_euclid(1_000_000_000) as i32,
    }
}

pub(crate) fn hex0x(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(2 + bytes.len() * 2);
    s.push_str("0x");
    s.push_str(&hex::encode(bytes));
    s
}

pub(crate) fn positive_ms(diff_ms: i64) -> u64 {
    u64::try_from(diff_ms).unwrap_or(0)
}

pub(crate) fn diff_ms(a_ns: i128, b_ns: i128) -> i64 {
    saturating_diff_ns(a_ns, b_ns) / 1_000_000
}

pub(crate) fn saturating_diff_ns(a_ns: i128, b_ns: i128) -> i64 {
    (a_ns - b_ns).clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}
