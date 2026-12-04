use std::fmt;
use std::marker::PhantomData;
use std::str::FromStr;

use serde::de::value::{F64Deserializer, I64Deserializer, U64Deserializer};
use serde::de::{Deserialize, Deserializer, EnumAccess, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};

const NO_VARIANT: &str = "data did not match any variant of untagged enum Content";

/// A proto3 JSON number, written as a JSON number or a string. Accepts the
/// values `pbjson::private::NumberDeserialize` accepts and fails with the same
/// errors, without buffering the value or building a discarded error first.
#[doc(hidden)]
#[derive(Debug, Copy, Clone, PartialOrd, PartialEq, Hash, Ord, Eq)]
pub struct NumberDeserialize<T>(pub T);

impl<'de, T> Deserialize<'de> for NumberDeserialize<T>
where
    T: FromStr + Deserialize<'de>,
    <T as FromStr>::Err: std::error::Error,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NumberVisitor(PhantomData)).map(Self)
    }
}

struct NumberVisitor<T>(PhantomData<T>);

impl<'de, T> NumberVisitor<T>
where
    T: FromStr + Deserialize<'de>,
    <T as FromStr>::Err: std::error::Error,
{
    fn parse<E: Error>(v: &str) -> Result<T, E> {
        v.parse().map_err(E::custom)
    }

    fn number<E: Error, D: Deserializer<'de, Error = E>>(d: D) -> Result<T, E> {
        T::deserialize(d).map_err(|_| E::custom(NO_VARIANT))
    }
}

impl<'de, T> Visitor<'de> for NumberVisitor<T>
where
    T: FromStr + Deserialize<'de>,
    <T as FromStr>::Err: std::error::Error,
{
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a number or a string")
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<T, E> {
        Self::parse(v)
    }

    fn visit_bytes<E: Error>(self, v: &[u8]) -> Result<T, E> {
        std::str::from_utf8(v).map_or_else(|_| Err(E::custom(NO_VARIANT)), Self::parse)
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<T, E> {
        Self::number(U64Deserializer::new(v))
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<T, E> {
        Self::number(I64Deserializer::new(v))
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<T, E> {
        Self::number(F64Deserializer::new(v))
    }

    fn visit_bool<E: Error>(self, _: bool) -> Result<T, E> {
        Err(E::custom(NO_VARIANT))
    }

    fn visit_i128<E: Error>(self, _: i128) -> Result<T, E> {
        Err(E::custom(NO_VARIANT))
    }

    fn visit_u128<E: Error>(self, _: u128) -> Result<T, E> {
        Err(E::custom(NO_VARIANT))
    }

    fn visit_char<E: Error>(self, _: char) -> Result<T, E> {
        Err(E::custom(NO_VARIANT))
    }

    fn visit_unit<E: Error>(self) -> Result<T, E> {
        Err(E::custom(NO_VARIANT))
    }

    fn visit_none<E: Error>(self) -> Result<T, E> {
        Err(E::custom(NO_VARIANT))
    }

    fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<T, D::Error> {
        IgnoredAny::deserialize(d)?;
        Err(D::Error::custom(NO_VARIANT))
    }

    fn visit_newtype_struct<D: Deserializer<'de>>(self, d: D) -> Result<T, D::Error> {
        IgnoredAny::deserialize(d)?;
        Err(D::Error::custom(NO_VARIANT))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<T, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Err(A::Error::custom(NO_VARIANT))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<T, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Err(A::Error::custom(NO_VARIANT))
    }

    fn visit_enum<A: EnumAccess<'de>>(self, data: A) -> Result<T, A::Error> {
        IgnoredAny.visit_enum(data)?;
        Err(A::Error::custom(NO_VARIANT))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fmt::Debug;
    use std::str::FromStr;

    use serde::Deserialize;

    use super::NumberDeserialize;

    #[derive(Deserialize)]
    #[serde(bound(deserialize = "NumberDeserialize<T>: Deserialize<'de>"))]
    struct Ours<T> {
        v: NumberDeserialize<T>,
    }

    #[derive(Deserialize)]
    #[serde(bound(deserialize = "pbjson::private::NumberDeserialize<T>: Deserialize<'de>"))]
    struct Pbjson<T> {
        v: pbjson::private::NumberDeserialize<T>,
    }

    #[derive(Deserialize)]
    struct OursKeys {
        v: BTreeMap<NumberDeserialize<u32>, u32>,
    }

    #[derive(Deserialize)]
    struct PbjsonKeys {
        v: BTreeMap<pbjson::private::NumberDeserialize<u32>, u32>,
    }

    const VALUES: &[&str] = &[
        "0",
        "7",
        "-1",
        "4294967295",
        "4294967296",
        "18446744073709551615",
        "18446744073709551616",
        "-9223372036854775809",
        "1.5",
        "1.0",
        "1e3",
        "-0.0",
        "52.52",
        r#""12""#,
        r#""-3""#,
        r#""1.5""#,
        r#""1e3""#,
        r#""abc""#,
        r#""""#,
        r#"" 1""#,
        r#""NaN""#,
        r#""Infinity""#,
        r#""\u0031\u0032""#,
        "null",
        "true",
        "[]",
        "[1, 2]",
        "{}",
        r#"{"a": [1, {"b": null}]}"#,
    ];

    fn check<T>()
    where
        T: FromStr + Debug + for<'de> Deserialize<'de>,
        <T as FromStr>::Err: std::error::Error,
    {
        for value in VALUES {
            let json = format!(r#"{{"w": 1, "v": {value}, "x": "y"}}"#);
            let ours = serde_json::from_str::<Ours<T>>(&json).map(|o| format!("{:?}", o.v.0));
            let theirs = serde_json::from_str::<Pbjson<T>>(&json).map(|o| format!("{:?}", o.v.0));
            assert_eq!(
                ours.map_err(|e| e.to_string()),
                theirs.map_err(|e| e.to_string()),
                "{} from {json}",
                std::any::type_name::<T>()
            );
        }
    }

    #[test]
    fn accepts_and_rejects_what_pbjson_does() {
        check::<u32>();
        check::<i32>();
        check::<u64>();
        check::<i64>();
        check::<f32>();
        check::<f64>();
    }

    #[test]
    fn map_keys_parse_like_pbjson() {
        for json in [
            r#"{"v": {"5": 1, "6": 2}}"#,
            r#"{"v": {"x": 1}}"#,
            r#"{"v": {"-1": 1}}"#,
        ] {
            let ours = serde_json::from_str::<OursKeys>(json)
                .map(|o| o.v.into_iter().map(|(k, v)| (k.0, v)).collect::<Vec<_>>());
            let theirs = serde_json::from_str::<PbjsonKeys>(json)
                .map(|o| o.v.into_iter().map(|(k, v)| (k.0, v)).collect::<Vec<_>>());
            assert_eq!(
                ours.map_err(|e| e.to_string()),
                theirs.map_err(|e| e.to_string()),
                "{json}"
            );
        }
    }
}
