use std::{fmt::Write as _, time::Duration};

use serde::{Deserialize, Deserializer, Serializer};

/// Parses a duration such as `1h30m`, `1.5s` or `250ms`: a sequence of
/// decimal numbers, each with a unit of `ns`, `us` (or `µs`), `ms`, `s`, `m` or
/// `h`. A bare `0` is zero.
pub fn parse(s: &str) -> Result<Duration, String> {
    let s = s.trim();
    if s == "0" || s.is_empty() {
        return Ok(Duration::ZERO);
    }
    let mut total = 0f64;
    let mut rest = s;
    while !rest.is_empty() {
        let num_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .ok_or_else(|| format!("missing unit in duration {s:?}"))?;
        let value: f64 = rest[..num_end]
            .parse()
            .map_err(|_| format!("invalid duration {s:?}"))?;
        rest = &rest[num_end..];
        let unit_end = rest
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(rest.len());
        let unit = &rest[..unit_end];
        rest = &rest[unit_end..];
        let mult = match unit {
            "ns" => 1e-9,
            "us" | "µs" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return Err(format!("unknown unit {unit:?} in duration {s:?}")),
        };
        total += value * mult;
    }
    if total * 1e9 > i64::MAX as f64 {
        return Err(format!("duration {s:?} is out of range"));
    }
    Duration::try_from_secs_f64(total).map_err(|_| format!("duration {s:?} is out of range"))
}

/// Formats `d` the way [`parse`] reads it, as in config files and log fields:
/// `0s`, `42ns`, `1.5µs`, `250ms`, `12s`, `1m0s`, `1h2m3.5s`.
pub fn format(d: Duration) -> String {
    let nanos = d.as_nanos();
    match nanos {
        0 => "0s".to_string(),
        1..1_000 => format!("{nanos}ns"),
        1_000..1_000_000 => format!("{}µs", decimal(nanos, 1_000)),
        1_000_000..1_000_000_000 => format!("{}ms", decimal(nanos, 1_000_000)),
        _ => {
            let secs = nanos / 1_000_000_000;
            let (hours, minutes) = (secs / 3600, secs % 3600 / 60);
            let mut out = String::new();
            if hours > 0 {
                let _ = write!(out, "{hours}h");
            }
            if hours > 0 || minutes > 0 {
                let _ = write!(out, "{minutes}m");
            }
            let _ = write!(out, "{}s", decimal(nanos % 60_000_000_000, 1_000_000_000));
            out
        }
    }
}

fn decimal(value: u128, unit: u128) -> String {
    let (whole, rem) = (value / unit, value % unit);
    if rem == 0 {
        return whole.to_string();
    }
    let width = unit.ilog10() as usize;
    let digits = format!("{rem:0width$}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Duration, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        S(String),
        N(u64),
    }
    match Raw::deserialize(d)? {
        Raw::S(s) => parse(&s).map_err(serde::de::Error::custom),
        Raw::N(n) => Ok(Duration::from_nanos(n)),
    }
}

pub fn serialize<S: Serializer>(d: &Duration, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&format!("{}s", d.as_secs_f64()))
}

pub mod option {
    use super::{Deserialize, Deserializer, Duration, Serializer, parse};

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
        let v: Option<String> = Option::deserialize(d)?;
        v.map(|s| parse(&s).map_err(serde::de::Error::custom)).transpose()
    }

    pub fn serialize<S: Serializer>(d: &Option<Duration>, s: S) -> Result<S::Ok, S::Error> {
        match d {
            Some(d) => super::serialize(d, s),
            None => s.serialize_none(),
        }
    }
}

/// A list of duration strings; `null` decodes to an empty list.
pub mod vec {
    use super::{Deserialize, Deserializer, Duration, Serializer, parse};

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Duration>, D::Error> {
        let raw: Option<Vec<String>> = Option::deserialize(d)?;
        raw.unwrap_or_default()
            .iter()
            .map(|s| parse(s).map_err(serde::de::Error::custom))
            .collect()
    }

    pub fn serialize<S: Serializer>(v: &[Duration], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(v.iter().map(|d| format!("{}s", d.as_secs_f64())))
    }
}

/// A duration that keeps its sign, so config validation can reject negative
/// values with its own message instead of failing to parse them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Signed {
    negative: bool,
    magnitude: Duration,
}

impl Signed {
    pub fn is_negative(self) -> bool {
        self.negative && !self.magnitude.is_zero()
    }

    /// The duration, or zero when it is negative.
    pub fn get(self) -> Duration {
        if self.negative {
            Duration::ZERO
        } else {
            self.magnitude
        }
    }
}

impl From<Duration> for Signed {
    fn from(magnitude: Duration) -> Self {
        Self {
            negative: false,
            magnitude,
        }
    }
}

pub fn parse_signed(s: &str) -> Result<Signed, String> {
    let s = s.trim();
    let (negative, rest) = match s.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    Ok(Signed {
        negative,
        magnitude: parse(rest)?,
    })
}

impl<'de> Deserialize<'de> for Signed {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            S(String),
            N(i64),
        }
        match Raw::deserialize(d)? {
            Raw::S(s) => parse_signed(&s).map_err(serde::de::Error::custom),
            Raw::N(n) => Ok(Self {
                negative: n < 0,
                magnitude: Duration::from_nanos(n.unsigned_abs()),
            }),
        }
    }
}

impl serde::Serialize for Signed {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let sign = if self.is_negative() { "-" } else { "" };
        s.serialize_str(&format!("{sign}{}s", self.magnitude.as_secs_f64()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_durations_keep_their_sign() {
        let neg = parse_signed("-1.5s").unwrap();
        assert!(neg.is_negative());
        assert_eq!(neg.get(), Duration::ZERO);
        let pos = parse_signed("90s").unwrap();
        assert!(!pos.is_negative());
        assert_eq!(pos.get(), Duration::from_secs(90));
        assert!(!parse_signed("-0s").unwrap().is_negative());
        assert!(parse_signed("-x").is_err());
    }

    #[test]
    fn formats_durations() {
        assert_eq!(format(Duration::ZERO), "0s");
        assert_eq!(format(Duration::from_nanos(42)), "42ns");
        assert_eq!(format(Duration::from_micros(250)), "250µs");
        assert_eq!(format(Duration::from_micros(1500)), "1.5ms");
        assert_eq!(format(Duration::from_millis(250)), "250ms");
        assert_eq!(format(Duration::from_millis(1500)), "1.5s");
        assert_eq!(format(Duration::from_secs(12)), "12s");
        assert_eq!(format(Duration::from_secs(60)), "1m0s");
        assert_eq!(format(Duration::from_millis(351_187)), "5m51.187s");
        assert_eq!(format(Duration::from_secs(3605)), "1h0m5s");
        assert_eq!(format(Duration::from_secs(3723)), "1h2m3s");
        assert_eq!(format(Duration::from_hours(336)), "336h0m0s");
        assert_eq!(
            format(Duration::from_nanos(7_200_000_000_001)),
            "2h0m0.000000001s"
        );
    }

    #[test]
    fn parses_durations() {
        assert_eq!(parse("5s").unwrap(), Duration::from_secs(5));
        assert_eq!(parse("0.5s").unwrap(), Duration::from_millis(500));
        assert_eq!(parse("1m30s").unwrap(), Duration::from_secs(90));
        assert_eq!(parse("150ms").unwrap(), Duration::from_millis(150));
        assert_eq!(parse("2h").unwrap(), Duration::from_secs(7200));
        assert!(parse("5x").is_err());
        assert_eq!(
            parse("99999999999999999999h"),
            Err("duration \"99999999999999999999h\" is out of range".to_string())
        );
        assert_eq!(parse("2562047h").unwrap(), Duration::from_hours(2_562_047));
        assert_eq!(
            parse("10000000000000000000s"),
            Err("duration \"10000000000000000000s\" is out of range".to_string())
        );
        assert!(parse("2562048h").is_err());
    }
}
