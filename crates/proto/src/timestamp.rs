use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// `google.protobuf.Timestamp` with its proto3 JSON mapping (RFC 3339, `Z`
/// suffix, 0, 3, 6 or 9 fractional digits).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, prost::Message)]
pub struct Timestamp {
    #[prost(int64, tag = "1")]
    pub seconds: i64,
    #[prost(int32, tag = "2")]
    pub nanos: i32,
}

impl Timestamp {
    pub fn now() -> Self {
        SystemTime::now().into()
    }

    pub fn to_datetime(self) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp(self.seconds, u32::try_from(self.nanos).ok()?)
    }
}

impl From<SystemTime> for Timestamp {
    fn from(t: SystemTime) -> Self {
        match t.duration_since(UNIX_EPOCH) {
            Ok(d) => Self {
                seconds: d.as_secs() as i64,
                nanos: d.subsec_nanos() as i32,
            },
            Err(e) => {
                let d = e.duration();
                let (mut seconds, mut nanos) = (-(d.as_secs() as i64), -(d.subsec_nanos() as i32));
                if nanos < 0 {
                    seconds -= 1;
                    nanos += 1_000_000_000;
                }
                Self { seconds, nanos }
            }
        }
    }
}

impl TryFrom<Timestamp> for SystemTime {
    type Error = TimestampOutOfRange;

    fn try_from(t: Timestamp) -> Result<Self, TimestampOutOfRange> {
        let nanos = Duration::from_nanos(u64::try_from(t.nanos).map_err(|_| TimestampOutOfRange)?);
        let seconds = Duration::from_secs(t.seconds.unsigned_abs());
        if t.seconds >= 0 {
            UNIX_EPOCH.checked_add(seconds)
        } else {
            UNIX_EPOCH.checked_sub(seconds)
        }
        .and_then(|t| t.checked_add(nanos))
        .ok_or(TimestampOutOfRange)
    }
}

/// A [`Timestamp`] with negative nanoseconds or outside the range of [`SystemTime`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimestampOutOfRange;

impl std::fmt::Display for TimestampOutOfRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("timestamp out of range")
    }
}

impl std::error::Error for TimestampOutOfRange {}

impl<Tz: chrono::TimeZone> From<DateTime<Tz>> for Timestamp {
    fn from(t: DateTime<Tz>) -> Self {
        Self {
            seconds: t.timestamp(),
            nanos: t.timestamp_subsec_nanos() as i32,
        }
    }
}

impl From<pbjson_types::Timestamp> for Timestamp {
    fn from(t: pbjson_types::Timestamp) -> Self {
        Self {
            seconds: t.seconds,
            nanos: t.nanos,
        }
    }
}

impl From<Timestamp> for pbjson_types::Timestamp {
    fn from(t: Timestamp) -> Self {
        Self {
            seconds: t.seconds,
            nanos: t.nanos,
        }
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let dt = self
            .to_datetime()
            .ok_or_else(|| serde::ser::Error::custom("timestamp out of range"))?;
        s.serialize_str(&dt.to_rfc3339_opts(SecondsFormat::AutoSi, true))
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let dt = DateTime::parse_from_rfc3339(&s).map_err(serde::de::Error::custom)?;
        Ok(dt.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_follows_the_proto3_mapping() {
        let cases = [
            (
                Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 0,
                },
                "\"2023-11-14T22:13:20Z\"",
            ),
            (
                Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 120_000_000,
                },
                "\"2023-11-14T22:13:20.120Z\"",
            ),
            (
                Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 123_456_789,
                },
                "\"2023-11-14T22:13:20.123456789Z\"",
            ),
            (
                Timestamp {
                    seconds: 1_700_000_000,
                    nanos: 123_456_000,
                },
                "\"2023-11-14T22:13:20.123456Z\"",
            ),
        ];
        for (ts, json) in cases {
            assert_eq!(serde_json::to_string(&ts).unwrap(), json);
            assert_eq!(serde_json::from_str::<Timestamp>(json).unwrap(), ts);
        }
    }

    #[test]
    fn converts_to_system_time_only_within_its_range() {
        let t = Timestamp {
            seconds: -1,
            nanos: 500_000_000,
        };
        assert_eq!(
            SystemTime::try_from(t),
            Ok(UNIX_EPOCH - Duration::from_millis(500))
        );
        for t in [
            Timestamp {
                seconds: i64::MAX,
                nanos: 1_999_999_999,
            },
            Timestamp {
                seconds: 0,
                nanos: -1,
            },
        ] {
            assert_eq!(SystemTime::try_from(t), Err(TimestampOutOfRange));
        }
    }
}
