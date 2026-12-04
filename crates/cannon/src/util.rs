#![expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(crate) use xatu_common::bytes::{count_consecutive_empty_bytes, hex0x};
use xatu_proto::Timestamp;
pub(crate) use xatu_proto::wrappers::{boolv, i64v, sv as strv, u32v, u64v};

pub(crate) fn ts(d: Duration) -> Option<Timestamp> {
    Some(Timestamp::from(UNIX_EPOCH + d))
}

pub(crate) fn now() -> Option<Timestamp> {
    Some(Timestamp::from(SystemTime::now()))
}
