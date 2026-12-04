#![expect(clippy::unnecessary_wraps, reason = "proto wrapper fields are optional")]

pub(crate) use xatu_common::bytes::hex0x;
pub(crate) use xatu_proto::wrappers::{boolv, i64v, sv, u32v, u64v};
use xatu_proto::{Timestamp, pbjson_types::FloatValue};

pub(crate) fn f32v(value: f32) -> Option<FloatValue> {
    Some(FloatValue { value })
}

pub(crate) fn timestamp(ns: i128) -> Timestamp {
    Timestamp {
        seconds: ns.div_euclid(1_000_000_000) as i64,
        nanos: ns.rem_euclid(1_000_000_000) as i32,
    }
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
