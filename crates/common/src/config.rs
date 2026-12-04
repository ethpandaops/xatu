use std::{collections::HashMap, path::Path, sync::LazyLock};

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use saphyr_parser::{Event, Parser, ScalarStyle};
use serde::de::DeserializeOwned;

static ENV_VAR: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(clippy::expect_used, reason = "constant pattern")]
    Regex::new(r"\$\{([^}:]+)(?::-([^}]*))?\}").expect("valid regex")
});

const KAFKA_TOPIC_VARIABLES: [&str; 2] = ["${EVENT_NAME}", "${event-name}"];

#[derive(Clone)]
enum Shape {
    Scalar { untagged_plain: bool },
    Sequence(Vec<Shape>),
    Mapping(Vec<Shape>),
}

enum Open {
    Sequence(usize, Vec<Shape>),
    Mapping(usize, Vec<Shape>),
}

fn shape(text: &str) -> Result<Option<Shape>> {
    let mut anchors: HashMap<usize, Shape> = HashMap::new();
    let mut open: Vec<Open> = Vec::new();
    let mut root = None;
    for event in Parser::new_from_str(text) {
        let (event, _) = event?;
        let (anchor, node) = match event {
            Event::Scalar(_, style, anchor, tag) => (
                anchor,
                Shape::Scalar {
                    untagged_plain: style == ScalarStyle::Plain && tag.is_none(),
                },
            ),
            Event::Alias(id) => match anchors.get(&id) {
                Some(node) => (0, node.clone()),
                None => continue,
            },
            Event::SequenceStart(anchor, _) => {
                open.push(Open::Sequence(anchor, Vec::new()));
                continue;
            }
            Event::MappingStart(anchor, _) => {
                open.push(Open::Mapping(anchor, Vec::new()));
                continue;
            }
            Event::SequenceEnd | Event::MappingEnd => match open.pop() {
                Some(Open::Sequence(anchor, items)) => (anchor, Shape::Sequence(items)),
                Some(Open::Mapping(anchor, entries)) => (
                    anchor,
                    Shape::Mapping(entries.into_iter().skip(1).step_by(2).collect()),
                ),
                None => continue,
            },
            _ => continue,
        };
        if anchor != 0 {
            anchors.insert(anchor, node.clone());
        }
        match open.last_mut() {
            Some(Open::Sequence(_, children) | Open::Mapping(_, children)) => children.push(node),
            None => {
                root.get_or_insert(node);
            }
        }
    }
    Ok(root)
}

fn expand_str(text: &str, missing: &mut Vec<String>) -> String {
    ENV_VAR
        .replace_all(text, |caps: &regex::Captures<'_>| {
            let whole = &caps[0];
            if KAFKA_TOPIC_VARIABLES.contains(&whole) {
                return whole.to_string();
            }
            let name = &caps[1];
            match std::env::var(name) {
                Ok(v) if !v.is_empty() => v,
                _ => {
                    if let Some(default) = caps.get(2) {
                        default.as_str().to_string()
                    } else {
                        if !missing.iter().any(|m| m == name) {
                            missing.push(name.to_string());
                        }
                        String::new()
                    }
                }
            }
        })
        .into_owned()
}

fn plain_scalar(text: String) -> serde_yaml::Value {
    if text.is_empty() {
        return serde_yaml::Value::Null;
    }
    if !text.contains(|c: char| c.is_whitespace() || c == '#')
        && let Ok(v @ (serde_yaml::Value::Bool(_) | serde_yaml::Value::Number(_))) =
            serde_yaml::from_str(&text)
    {
        return v;
    }
    serde_yaml::Value::String(text)
}

fn expand_value(value: &mut serde_yaml::Value, shape: Option<&Shape>, missing: &mut Vec<String>) {
    match value {
        serde_yaml::Value::String(text) => {
            if !text.contains("${") {
                return;
            }
            let expanded = expand_str(text, missing);
            *value = match shape {
                Some(Shape::Scalar { untagged_plain: true }) => plain_scalar(expanded),
                _ => serde_yaml::Value::String(expanded),
            };
        }
        serde_yaml::Value::Sequence(items) => {
            let shapes = match shape {
                Some(Shape::Sequence(shapes)) => shapes.as_slice(),
                _ => &[],
            };
            for (i, item) in items.iter_mut().enumerate() {
                expand_value(item, shapes.get(i), missing);
            }
        }
        serde_yaml::Value::Mapping(entries) => {
            let shapes = match shape {
                Some(Shape::Mapping(shapes)) => shapes.as_slice(),
                _ => &[],
            };
            for (i, (_, item)) in entries.iter_mut().enumerate() {
                expand_value(item, shapes.get(i), missing);
            }
        }
        serde_yaml::Value::Tagged(tagged) => expand_value(&mut tagged.value, shape, missing),
        serde_yaml::Value::Null | serde_yaml::Value::Bool(_) | serde_yaml::Value::Number(_) => {}
    }
}

fn expand_env(text: &str, value: &mut serde_yaml::Value) -> Result<()> {
    if !text.contains("${") {
        return Ok(());
    }
    let shape = shape(text)?;
    let mut missing = Vec::new();
    expand_value(value, shape.as_ref(), &mut missing);
    if !missing.is_empty() {
        bail!(
            "config references unset or empty environment variables: {}",
            missing.join(", ")
        );
    }
    Ok(())
}

/// The `env` environment variable when it is set and not empty, else `flag`
/// when it is not empty.
pub fn env_or_flag(flag: Option<&str>, env: &str) -> Option<String> {
    std::env::var(env)
        .ok()
        .filter(|v| !v.is_empty())
        .or_else(|| flag.filter(|v| !v.is_empty()).map(str::to_string))
}

/// Reads a config file, reporting I/O errors as `open <path>: <errno text>`.
pub fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| open_error(path, &e))
}

pub fn open_error(path: &Path, e: &std::io::Error) -> anyhow::Error {
    anyhow!("open {}: {}", path.display(), crate::net::os_error_text(e))
}

/// Drops mapping entries whose value is `null`, so they decode to the field's
/// default: a config accepts `null` for any field, which serde rejects for
/// non-`Option` fields.
pub fn strip_nulls(v: &mut serde_yaml::Value) {
    match v {
        serde_yaml::Value::Mapping(m) => {
            m.retain(|_, v| !v.is_null());
            for (_, v) in m.iter_mut() {
                strip_nulls(v);
            }
        }
        serde_yaml::Value::Sequence(s) => s.iter_mut().for_each(strip_nulls),
        serde_yaml::Value::Tagged(t) => strip_nulls(&mut t.value),
        _ => {}
    }
}

/// Parses the config document `text` read from `path`, treating `null` fields as
/// unset (see [`strip_nulls`]) and expanding `${VAR}` and `${VAR:-default}` in its
/// values as the README describes: only scalar values, never mapping keys or
/// comments, so a variable's value is used exactly as set; an unquoted
/// placeholder takes the type of its value, and one that expands to nothing is
/// unset; `${EVENT_NAME}` and `${event-name}`
/// stay for the kafka output. A `${VAR}` whose variable is unset or empty is an
/// error naming every such variable.
pub fn parse_yaml(text: &str, path: &Path) -> Result<serde_yaml::Value> {
    let mut v: serde_yaml::Value =
        serde_yaml::from_str(text).with_context(|| format!("parsing config {}", path.display()))?;
    expand_env(text, &mut v)?;
    if v.is_null() {
        v = serde_yaml::Value::Mapping(serde_yaml::Mapping::default());
    }
    strip_nulls(&mut v);
    Ok(v)
}

static PLAIN_INT_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(clippy::expect_used, reason = "constant pattern")]
    Regex::new(
        r"(?m)^([ \t]*[^\s#'\x22-][^:#\n]*:[ \t]+)([-+]?(?:0[xX][0-9a-fA-F_]+|0[oO][0-7_]+|0[bB][01_]+|[0-9][0-9_]*))([ \t]*(?:#[^\n]*)?)$",
    )
    .expect("valid regex")
});

fn split_int(int: &str) -> (bool, u32, String) {
    let digits = int.replace('_', "");
    let (negative, digits) = match digits.strip_prefix('-') {
        Some(d) => (true, d),
        None => (false, digits.strip_prefix('+').unwrap_or(&digits)),
    };
    let (radix, digits) = match digits.get(..2).map(str::to_ascii_lowercase).as_deref() {
        Some("0x") => (16, &digits[2..]),
        Some("0o") => (8, &digits[2..]),
        Some("0b") => (2, &digits[2..]),
        _ => (10, digits),
    };
    (negative, radix, digits.to_string())
}

/// Parses YAML, resolving plain integer scalars that do not fit in 64 bits:
/// hexadecimal, octal and binary ones become strings and decimal ones become
/// floats. `serde_yaml` cannot represent them at all, so an
/// unquoted address such as `DEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa`
/// in a consensus `config.yaml` would otherwise fail the whole document.
/// Only `key: value` lines are rewritten.
pub fn parse_yaml_wide_ints(data: &[u8]) -> Result<serde_yaml::Value> {
    let text = String::from_utf8_lossy(data);
    let text = PLAIN_INT_VALUE.replace_all(&text, |c: &regex::Captures<'_>| {
        let (key, int, rest) = (&c[1], &c[2], &c[3]);
        let (negative, radix, digits) = split_int(int);
        match u64::from_str_radix(&digits, radix) {
            Ok(v) if !negative || v <= i64::MIN.unsigned_abs() => format!("{key}{int}{rest}"),
            _ if radix == 10 => format!("{key}{}{digits}.0{rest}", if negative { "-" } else { "" }),
            _ => format!("{key}'{int}'{rest}"),
        }
    });
    Ok(serde_yaml::from_str(&text)?)
}

/// Sets `path` in a config block to `value` unless the block already sets it to
/// a non-`null` value. Missing (or `null`) parent mappings are created.
pub fn set_default(root: &mut serde_yaml::Value, path: &[&str], value: serde_yaml::Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let mut node = root;
    for key in parents {
        if node.is_null() {
            *node = serde_yaml::Value::Mapping(serde_yaml::Mapping::default());
        }
        let serde_yaml::Value::Mapping(m) = node else {
            return;
        };
        node = m.entry((*key).into()).or_insert(serde_yaml::Value::Null);
    }
    if node.is_null() {
        *node = serde_yaml::Value::Mapping(serde_yaml::Mapping::default());
    }
    if let serde_yaml::Value::Mapping(m) = node {
        let entry = m.entry((*last).into()).or_insert(serde_yaml::Value::Null);
        if entry.is_null() {
            *entry = value;
        }
    }
}

/// Decodes a parsed config value into `T`. Like Go's yaml.v3, a string field
/// also accepts a number or boolean scalar, as its text.
pub fn decode<T: DeserializeOwned>(value: &serde_yaml::Value) -> Result<T, serde_yaml::Error> {
    T::deserialize(value).or_else(|err| {
        serde_yaml::to_string(value)
            .ok()
            .and_then(|text| serde_yaml::from_str(&text).ok())
            .ok_or(err)
    })
}

/// Decodes an already expanded config block (a `xatu run` service's `config`)
/// the way [`load`] decodes a file; a missing block decodes to the defaults.
pub fn from_value<T: DeserializeOwned>(mut value: serde_yaml::Value) -> Result<T> {
    if value.is_null() {
        value = serde_yaml::Value::Mapping(serde_yaml::Mapping::default());
    }
    strip_nulls(&mut value);
    Ok(decode(&value)?)
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let value = parse_yaml(&read(path)?, path)?;
    decode(&value).with_context(|| format!("parsing config {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_integers_wider_than_64_bits() {
        let v = parse_yaml_wide_ints(
            b"DEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa # deposit\n\
              TERMINAL_TOTAL_DIFFICULTY: 58750000000000000000000\n\
              DEPOSIT_CHAIN_ID: 7032118028\n\
              GENESIS_FORK_VERSION: 0x10000038\n\
              FAR_FUTURE: 18446744073709551615\n\
              NEGATIVE: -9223372036854775809\n\
              NAME: '0x1234'\n",
        )
        .unwrap();
        assert_eq!(
            v["DEPOSIT_CONTRACT_ADDRESS"].as_str(),
            Some("0x00000000219ab540356cBB839Cbe05303d7705Fa")
        );
        assert_eq!(v["TERMINAL_TOTAL_DIFFICULTY"].as_f64(), Some(5.875e22));
        assert_eq!(v["DEPOSIT_CHAIN_ID"].as_u64(), Some(7_032_118_028));
        assert_eq!(v["GENESIS_FORK_VERSION"].as_u64(), Some(0x1000_0038));
        assert_eq!(v["FAR_FUTURE"].as_u64(), Some(u64::MAX));
        assert_eq!(v["NEGATIVE"].as_f64(), Some(-9_223_372_036_854_775_809.0));
        assert_eq!(v["NAME"].as_str(), Some("0x1234"));
    }

    #[test]
    fn null_fields_take_their_default() {
        #[derive(serde::Deserialize)]
        #[serde(default)]
        struct C {
            names: Vec<String>,
            level: String,
            inner: Inner,
        }
        #[derive(serde::Deserialize)]
        struct Inner {
            n: u32,
        }
        impl Default for C {
            fn default() -> Self {
                Self {
                    names: vec![],
                    level: "info".into(),
                    inner: Inner { n: 7 },
                }
            }
        }
        let v = parse_yaml("names:\nlevel: ~\ninner:\n", Path::new("c.yaml")).unwrap();
        let c: C = serde_yaml::from_value(v).unwrap();
        assert_eq!(c.names, Vec::<String>::new());
        assert_eq!(c.level, "info");
        assert_eq!(c.inner.n, 7);
    }

    #[test]
    fn reports_missing_variables() {
        let err = parse_yaml(
            "a: ${XATU_TEST_MISSING}\nb: ${XATU_TEST_MISSING}\n",
            Path::new("c.yaml"),
        )
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "config references unset or empty environment variables: XATU_TEST_MISSING"
        );
    }
}
