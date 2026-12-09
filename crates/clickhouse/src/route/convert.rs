use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use pbjson_types::{BoolValue, Int64Value, StringValue, UInt32Value, UInt64Value};
use ruint::aliases::U256;
use xatu_ethereum::client_version::split_semver;

pub const BUILDER_INDEX_SELF_BUILT: u64 = u64::MAX;

pub fn u64v(v: Option<&UInt64Value>) -> u64 {
    v.map_or(0, |v| v.value)
}

pub fn u32v(v: Option<&UInt32Value>) -> u32 {
    v.map_or(0, |v| v.value)
}

pub fn i64v(v: Option<&Int64Value>) -> i64 {
    v.map_or(0, |v| v.value)
}

pub fn boolv(v: Option<&BoolValue>) -> bool {
    v.is_some_and(|v| v.value)
}

pub fn strv(v: Option<&StringValue>) -> &str {
    v.map_or("", |v| v.value.as_str())
}

fn parse_ip(raw: &str) -> Option<Ipv6Addr> {
    if raw.is_empty() {
        return None;
    }
    match raw.parse::<IpAddr>().ok()? {
        IpAddr::V4(v4) => Some(v4.to_ipv6_mapped()),
        IpAddr::V6(v6) => Some(v6),
    }
}

pub fn normalize_ip_to_ipv6(raw: &str) -> Ipv6Addr {
    parse_ip(raw).unwrap_or(Ipv6Addr::UNSPECIFIED)
}

pub fn normalize_ip_to_ipv6_nullable(raw: &str) -> Option<Ipv6Addr> {
    parse_ip(raw)
}

pub fn parse_ipv6(raw: &str) -> Ipv6Addr {
    parse_ip(raw).unwrap_or(Ipv6Addr::UNSPECIFIED)
}

pub fn parse_ipv4(raw: &str) -> Ipv4Addr {
    raw.parse::<Ipv4Addr>().unwrap_or(Ipv4Addr::UNSPECIFIED)
}

pub fn parse_uuid(raw: &str) -> uuid::Uuid {
    uuid::Uuid::parse_str(raw).unwrap_or_default()
}

/// A transaction's fee cap, taken from the nullable value and falling back to the deprecated
/// non-nullable field for an event written before it existed. Types 0 and 1 sign a gas price
/// rather than a cap, so a zero from the old field is absent rather than a cap of zero.
pub fn fee_cap(value: Option<u64>, deprecated: u64, transaction_type: u32) -> Option<u64> {
    value.or_else(|| (!matches!(transaction_type, 0 | 1)).then_some(deprecated))
}

pub fn nullable_builder_index(raw: u64) -> Option<u64> {
    (raw != BUILDER_INDEX_SELF_BUILT).then_some(raw)
}

pub fn normalize_consensus_version(raw: &str) -> &str {
    if raw.is_empty() {
        return "";
    }
    let mut parts = raw.splitn(3, '/');
    let first = parts.next();
    match (first, parts.next()) {
        (Some(_), Some(second)) => second,
        _ => raw,
    }
}

pub fn parse_consensus_version(raw: &str) -> (&str, &str, &str, &str) {
    let normalized = normalize_consensus_version(raw);
    if normalized.is_empty() {
        return ("", "", "", "");
    }
    let version = normalized.strip_prefix('v').unwrap_or(normalized);
    let version = version.strip_prefix('V').unwrap_or(version);
    let (major, minor, patch) = split_semver(version);
    (normalized, major, minor, patch)
}

pub fn parse_u64_strict(s: &str) -> Option<u64> {
    if s.starts_with('+') {
        return None;
    }
    s.parse().ok()
}

pub fn parse_u128(s: &str) -> Result<u128, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(0);
    }
    let digits = s.strip_prefix('+').unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid UInt128 value: {s:?}"));
    }
    digits
        .parse::<u128>()
        .map_err(|_| format!("UInt128 value out of range: {s:?}"))
}

pub fn parse_u256(s: &str) -> Result<U256, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(U256::ZERO);
    }
    let digits = s.strip_prefix('+').unwrap_or(s);
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return U256::from_str_radix(digits, 10).map_err(|_| format!("UInt256 value out of range: {s:?}"));
    }
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")).unwrap_or(s);
    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("invalid UInt256 value: {s:?}"));
    }
    U256::from_str_radix(hex, 16).map_err(|_| format!("UInt256 value out of range: {s:?}"))
}

const SEA_A: u64 = 0x16f1_1fe8_9b0d_677c;
const SEA_B: u64 = 0xb480_a793_d8e6_c86c;
const SEA_C: u64 = 0x6fe2_e5aa_f078_ebc9;
const SEA_D: u64 = 0x14f9_94a4_c525_9381;

fn sea_diffuse(mut x: u64) -> u64 {
    x = x.wrapping_mul(0x6eed_0e9d_a4d9_4a4f);
    let a = x >> 32;
    let b = x >> 60;
    x ^= a >> b;
    x.wrapping_mul(0x6eed_0e9d_a4d9_4a4f)
}

#[expect(
    clippy::many_single_char_names,
    reason = "mirrors the SeaHash reference state names a, b, c, d"
)]
pub fn seahash64(s: &str) -> u64 {
    let data = s.as_bytes();
    let (mut a, mut b, mut c, mut d) = (SEA_A, SEA_B, SEA_C, SEA_D);
    for chunk in data.chunks(8) {
        let mut x = 0u64;
        for byte in chunk.iter().rev() {
            x = (x << 8) | u64::from(*byte);
        }
        let next = sea_diffuse(a ^ x);
        a = b;
        b = c;
        c = d;
        d = next;
    }
    sea_diffuse(a ^ b ^ c ^ d ^ data.len() as u64)
}

pub fn seahash_i64(s: &str) -> i64 {
    seahash64(s) as i64
}

pub fn to_valid_utf8(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_invalid = false;
    for chunk in raw.utf8_chunks() {
        if !chunk.valid().is_empty() {
            out.push_str(chunk.valid());
            last_invalid = false;
        }
        if !chunk.invalid().is_empty() {
            if !last_invalid || !chunk.valid().is_empty() {
                out.push('\u{FFFD}');
            }
            last_invalid = true;
        }
    }
    out
}

pub fn decode_hex(s: &str) -> Option<Vec<u8>> {
    let s = s.strip_prefix("0x").unwrap_or(s);
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

pub fn decode_graffiti(graffiti: &str) -> Option<(Vec<u8>, String)> {
    let raw = decode_hex(graffiti)?;
    if raw.len() != 32 {
        return None;
    }
    let end = raw.iter().rposition(|b| *b != 0).map_or(0, |p| p + 1);
    let text = to_valid_utf8(&raw[..end]);
    Some((raw, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consensus_version_parts() {
        assert_eq!(
            parse_consensus_version("Lighthouse/v4.5.0-abc/x86"),
            ("v4.5.0-abc", "4", "5", "0")
        );
        assert_eq!(parse_consensus_version(""), ("", "", "", ""));
        assert_eq!(parse_consensus_version("teku"), ("teku", "teku", "", ""));
    }

    #[test]
    fn seahash_matches_the_reference() {
        assert_eq!(seahash64("to be or not to be"), 1_988_685_042_348_123_509);
    }

    // A cannon that predates the wrappers writes only the deprecated uint64 fields, where a zero
    // on a type that signs a gas price means "no cap" and a zero on any other type is a real cap.
    #[test]
    fn a_fee_cap_falls_back_to_the_deprecated_field_by_transaction_type() {
        assert_eq!(fee_cap(Some(7), 0, 2), Some(7));
        assert_eq!(fee_cap(Some(0), 9, 2), Some(0));
        assert_eq!(fee_cap(None, 9, 2), Some(9));
        assert_eq!(fee_cap(None, 0, 2), Some(0));
        assert_eq!(fee_cap(None, 0, 0), None);
        assert_eq!(fee_cap(None, 0, 1), None);
        // A type that signs a cap keeps it even when the writer also sent the wrapper as absent.
        assert_eq!(fee_cap(None, 3, 4), Some(3));
    }

    #[test]
    fn uint256_parsing() {
        assert_eq!(parse_u256("10").ok(), Some(U256::from(10u64)));
        assert_eq!(parse_u256("0x10").ok(), Some(U256::from(16u64)));
        assert!(parse_u256("zz").is_err());
    }

    #[test]
    fn ip_normalisation() {
        assert_eq!(
            normalize_ip_to_ipv6_nullable("1.2.3.4").map(|a| a.to_string()),
            Some("::ffff:1.2.3.4".to_string())
        );
        assert_eq!(normalize_ip_to_ipv6_nullable("nope"), None);
    }
}
