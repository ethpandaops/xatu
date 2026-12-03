use std::{path::Path, sync::LazyLock};

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;
use serde::de::DeserializeOwned;

static ENV_VAR: LazyLock<Regex> = LazyLock::new(|| {
    #[expect(clippy::expect_used, reason = "constant pattern")]
    Regex::new(r"\$\{([^}:]+)(?::-([^}]*))?\}").expect("valid regex")
});

const KAFKA_TOPIC_VARIABLES: [&str; 2] = ["${EVENT_NAME}", "${event-name}"];

/// Expands `${VAR}` and `${VAR:-default}` references outside comment lines,
/// leaving the Kafka topic pattern variables untouched.
pub fn expand_env(data: &str) -> Result<String> {
    if !data.contains("${") {
        return Ok(data.to_string());
    }
    let mut missing: Vec<String> = Vec::new();
    let mut out = String::with_capacity(data.len());
    for line in data.split_inclusive('\n') {
        if line.trim_start().starts_with('#') {
            out.push_str(line);
            continue;
        }
        let expanded = ENV_VAR.replace_all(line, |caps: &regex::Captures<'_>| {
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
        });
        out.push_str(&expanded);
    }
    if !missing.is_empty() {
        bail!(
            "config references unset or empty environment variables: {}",
            missing.join(", ")
        );
    }
    Ok(out)
}

/// Reads a config file, reporting I/O errors the way Go's `os.ReadFile` does
/// (`open <path>: <errno text>`).
pub fn read(path: &Path) -> Result<String> {
    std::fs::read_to_string(path).map_err(|e| open_error(path, &e))
}

pub fn open_error(path: &Path, e: &std::io::Error) -> anyhow::Error {
    anyhow!("open {}: {}", path.display(), go_io_error(e))
}

fn go_io_error(e: &std::io::Error) -> String {
    let text = e.to_string();
    let text = text.split(" (os error").next().unwrap_or(&text);
    let mut chars = text.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_lowercase().chain(chars).collect())
}

/// Drops mapping entries whose value is `null`, so they decode to the field's
/// default. Go's YAML decoder accepts `null` for any field; serde rejects it for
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

/// Parses YAML the way Go's config loader accepts it (see [`strip_nulls`]).
pub fn parse_yaml(text: &str) -> Result<serde_yaml::Value> {
    let mut v: serde_yaml::Value = serde_yaml::from_str(text)?;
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

/// Parses YAML the way go-yaml (yaml.v3) resolves plain integer scalars that do
/// not fit in 64 bits: hexadecimal, octal and binary ones become strings and
/// decimal ones become floats. `serde_yaml` cannot represent them at all, so an
/// unquoted address such as `DEPOSIT_CONTRACT_ADDRESS: 0x00000000219ab540356cBB839Cbe05303d7705Fa`
/// in a consensus `config.yaml` would otherwise fail the whole document.
/// Only `key: value` lines are rewritten.
pub fn parse_go_yaml(data: &[u8]) -> Result<serde_yaml::Value> {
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

/// Sets `path` in a config block to `value` unless the block already sets it,
/// the way a field set before Go's YAML decoder runs is kept unless the YAML
/// overrides it. Missing (or `null`) parent mappings are created.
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

/// Decodes an already expanded config block (a `xatu run` service's `config`)
/// the way [`load`] decodes a file; a missing block decodes to the defaults.
pub fn from_value<T: DeserializeOwned>(mut value: serde_yaml::Value) -> Result<T> {
    if value.is_null() {
        value = serde_yaml::Value::Mapping(serde_yaml::Mapping::default());
    }
    strip_nulls(&mut value);
    Ok(serde_yaml::from_value(value)?)
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let raw = read(path)?;
    let expanded = expand_env(&raw)?;
    let value = parse_yaml(&expanded).with_context(|| format!("parsing config {}", path.display()))?;
    serde_yaml::from_value(value).with_context(|| format!("parsing config {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn go_yaml_keeps_integers_wider_than_64_bits() {
        let v = parse_go_yaml(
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
    fn expands_defaults_and_keeps_topic_variables() {
        let out =
            expand_env("a: ${XATU_TEST_UNSET:-fallback}\nt: xatu-${event-name}\n# ${IGNORED}\n").unwrap();
        assert_eq!(out, "a: fallback\nt: xatu-${event-name}\n# ${IGNORED}\n");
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
        let v = parse_yaml("names:\nlevel: ~\ninner:\n").unwrap();
        let c: C = serde_yaml::from_value(v).unwrap();
        assert_eq!(c.names, Vec::<String>::new());
        assert_eq!(c.level, "info");
        assert_eq!(c.inner.n, 7);
    }

    #[test]
    fn reports_missing_variables() {
        let err = expand_env("a: ${XATU_TEST_MISSING}\n").unwrap_err();
        assert!(err.to_string().contains("XATU_TEST_MISSING"));
    }
}
