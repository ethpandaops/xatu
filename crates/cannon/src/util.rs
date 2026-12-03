use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use xatu_proto::{
    Timestamp,
    pbjson_types::{BoolValue, Int64Value, StringValue, UInt32Value, UInt64Value},
};

pub(crate) fn hex0x(bytes: &[u8]) -> String {
    alloy_primitives::hex::encode_prefixed(bytes)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
pub(crate) fn u64v(v: u64) -> Option<UInt64Value> {
    Some(UInt64Value { value: v })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
pub(crate) fn i64v(v: i64) -> Option<Int64Value> {
    Some(Int64Value { value: v })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
pub(crate) fn u32v(v: u32) -> Option<UInt32Value> {
    Some(UInt32Value { value: v })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
pub(crate) fn strv(v: String) -> Option<StringValue> {
    Some(StringValue { value: v })
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "optional proto message fields take an Option"
)]
pub(crate) fn boolv(v: bool) -> Option<BoolValue> {
    Some(BoolValue { value: v })
}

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

pub(crate) fn count_consecutive_empty_bytes(bytes: &[u8], threshold: usize) -> usize {
    let mut count = 0;
    let mut zeros = 0;
    for &b in bytes {
        if b == 0 {
            zeros += 1;
        } else {
            if zeros > threshold {
                count += zeros;
            }
            zeros = 0;
        }
    }
    if zeros > threshold {
        count += zeros;
    }
    count
}

pub(crate) fn client_from_version(version: &str) -> String {
    const IDS: [&str; 16] = [
        "tysm",
        "caplin",
        "lighthouse",
        "nimbus",
        "teku",
        "prysm",
        "lodestar",
        "grandine",
        "silver",
        "geth",
        "besu",
        "nethermind",
        "erigon",
        "reth",
        "ethereumjs",
        "ethrex",
    ];
    let lower = version.to_lowercase();
    if let Some(id) = IDS.iter().find(|id| lower.contains(*id)) {
        return (*id).to_string();
    }
    if let Some((name, rest)) = lower.split_once('/') {
        let valid_name = name.len() >= 2
            && name.len() <= 32
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-');
        let rest = rest.strip_prefix('v').unwrap_or(rest);
        if valid_name && rest.starts_with(|c: char| c.is_ascii_digit()) {
            return name.to_string();
        }
    }
    "unknown".to_string()
}

pub(crate) fn go_duration(d: Duration) -> String {
    fn decimal(value: u128, unit: u128) -> String {
        let frac = value % unit;
        if frac == 0 {
            return (value / unit).to_string();
        }
        let width = unit.ilog10() as usize;
        let digits = format!("{frac:0width$}");
        format!("{}.{}", value / unit, digits.trim_end_matches('0'))
    }
    match d.as_nanos() {
        0 => "0s".to_string(),
        n if n < 1_000 => format!("{n}ns"),
        n if n < 1_000_000 => format!("{}µs", decimal(n, 1_000)),
        n if n < 1_000_000_000 => format!("{}ms", decimal(n, 1_000_000)),
        n => {
            let secs = n / 1_000_000_000;
            let seconds = decimal(n % 60_000_000_000, 1_000_000_000);
            match (secs / 3600, secs % 3600 / 60) {
                (0, 0) => format!("{seconds}s"),
                (0, m) => format!("{m}m{seconds}s"),
                (h, m) => format!("{h}h{m}m{seconds}s"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_formatting_helpers() {
        assert_eq!(hex0x(&[]), "0x");
        assert_eq!(hex0x(&[0xab, 0x01]), "0xab01");
        assert_eq!(count_consecutive_empty_bytes(&[1, 0, 0, 0, 0, 0, 1, 0, 0], 4), 5);
        assert_eq!(
            client_from_version("Lighthouse/v8.0.0-mock/x86_64-linux"),
            "lighthouse"
        );
        assert_eq!(client_from_version("foo/v1.2"), "foo");
        assert_eq!(client_from_version("???"), "unknown");
    }
}
