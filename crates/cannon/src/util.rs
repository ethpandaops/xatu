use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
pub(crate) use xatu_common::bytes::{count_consecutive_empty_bytes, hex0x};
use xatu_proto::Timestamp;
pub(crate) use xatu_proto::wrappers::{boolv, i64v, sv as strv, u32v, u64v};

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
pub(crate) fn ts(d: Duration) -> Option<Timestamp> {
    Some(Timestamp::from(UNIX_EPOCH + d))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
pub(crate) fn now() -> Option<Timestamp> {
    Some(Timestamp::from(SystemTime::now()))
}

pub(crate) fn kzg_to_versioned_hash(commitment: &[u8]) -> [u8; 32] {
    let mut h: [u8; 32] = Sha256::digest(commitment).into();
    h[0] = 0x01;
    h
}
