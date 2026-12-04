//! Optional `google.protobuf` wrapper message fields.

use pbjson_types::{BoolValue, Int64Value, StringValue, UInt32Value, UInt64Value};

pub fn u64v(value: u64) -> Option<UInt64Value> {
    Some(UInt64Value { value })
}

pub fn u32v(value: u32) -> Option<UInt32Value> {
    Some(UInt32Value { value })
}

pub fn i64v(value: i64) -> Option<Int64Value> {
    Some(Int64Value { value })
}

pub fn boolv(value: bool) -> Option<BoolValue> {
    Some(BoolValue { value })
}

pub fn sv(value: impl Into<String>) -> Option<StringValue> {
    Some(StringValue { value: value.into() })
}
