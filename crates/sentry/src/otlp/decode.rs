use std::fmt::Write as _;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fmt,
};

use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value::Value};
use xatu_proto::pbjson_types::UInt64Value;

pub(crate) const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// A string pattern, printed in failures by its source.
pub(crate) struct Pattern {
    source: &'static str,
    matches: fn(&str) -> bool,
}

impl Pattern {
    pub(crate) fn is_match(&self, s: &str) -> bool {
        (self.matches)(s)
    }
}

impl fmt::Display for Pattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.source)
    }
}

fn lower_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn decimal_digits(s: &str, max: usize) -> bool {
    s == "0"
        || (s.len() <= max
            && s.as_bytes().first().is_some_and(|b| matches!(b, b'1'..=b'9'))
            && s.bytes().all(|b| b.is_ascii_digit()))
}

fn hex_bytes(s: &str, min: usize, max: usize) -> bool {
    s.strip_prefix("0x")
        .is_some_and(|h| h.len() % 2 == 0 && (min..=max).contains(&(h.len() / 2)) && lower_hex(h))
}

pub(crate) static UUID: Pattern = Pattern {
    source: "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$",
    matches: |s| {
        s.len() == 36
            && s.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    b == b'-'
                } else {
                    b.is_ascii_hexdigit()
                }
            })
    },
};

pub(crate) static DECIMAL: Pattern = Pattern {
    source: r"^(0|[1-9]\d{0,18})$",
    matches: |s| decimal_digits(s, 19),
};

pub(crate) static UINT64: Pattern = Pattern {
    source: r"^(0|[1-9]\d{0,19})$",
    matches: |s| decimal_digits(s, 20),
};

pub(crate) static HEX: Pattern = Pattern {
    source: "^0x(?:[0-9a-f]{2})+$",
    matches: |s| hex_bytes(s, 1, usize::MAX),
};

pub(crate) static ROOT: Pattern = Pattern {
    source: "^0x[0-9a-f]{64}$",
    matches: |s| hex_bytes(s, 32, 32),
};

pub(crate) static WAP_PIECE_BITMAP: Pattern = Pattern {
    source: "^0x[0-9a-f]{16}$",
    matches: |s| hex_bytes(s, 8, 8),
};

pub(crate) static WAP_REQUEST_TAG: Pattern = Pattern {
    source: "^0x[0-9a-f]{32}$",
    matches: |s| hex_bytes(s, 16, 16),
};

pub(crate) static FORK_DIGEST: Pattern = Pattern {
    source: "^0x[0-9a-f]{8}$",
    matches: |s| hex_bytes(s, 4, 4),
};

pub(crate) static GOSSIP_ID: Pattern = Pattern {
    source: "^0x([0-9a-f]{2}){1,64}$",
    matches: |s| hex_bytes(s, 1, 64),
};

/// Whether `s` is a hyphenated UUID.
pub(crate) fn is_uuid(s: &str) -> bool {
    UUID.is_match(s)
}

/// A string quoted as Go's `%q` quotes it, so failure messages match the Go sentry.
pub(crate) fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        let printable = super::isprint::is_print(c);
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            _ if printable => out.push(c),
            '\u{7}' => out.push_str(r"\a"),
            '\u{8}' => out.push_str(r"\b"),
            '\u{c}' => out.push_str(r"\f"),
            '\n' => out.push_str(r"\n"),
            '\r' => out.push_str(r"\r"),
            '\t' => out.push_str(r"\t"),
            '\u{b}' => out.push_str(r"\v"),
            _ if c < ' ' || c == '\u{7f}' => {
                let _ = write!(out, r"\x{:02x}", u32::from(c));
            }
            _ if u32::from(c) < 0x10000 => {
                let _ = write!(out, r"\u{:04x}", u32::from(c));
            }
            _ => {
                let _ = write!(out, r"\U{:08x}", u32::from(c));
            }
        }
    }
    out.push('"');
    out
}

/// A string list formatted as Go's `%v` formats a `[]string`.
pub(crate) fn list(items: &[&str]) -> String {
    format!("[{}]", items.join(" "))
}

/// A float formatted as Go's `%v` and `strconv.FormatFloat(f, 'g', -1, 64)` format it.
pub(crate) fn float(f: f64) -> String {
    xatu_common::metrics::format_float(f)
}

/// Decodes typed values from OTLP attributes. It keeps the first failure, so
/// a converter can decode a whole record and check `err` once.
#[derive(Default)]
pub(crate) struct Decoder {
    err: RefCell<Option<String>>,
    strict_values: bool,
}

pub(crate) fn variant(v: Option<&AnyValue>) -> Option<&Value> {
    v.and_then(|v| v.value.as_ref())
}

fn kind(v: Option<&AnyValue>) -> &'static str {
    match variant(v) {
        Some(Value::StringValue(_)) => "string",
        Some(Value::BoolValue(_)) => "boolean",
        Some(Value::IntValue(_)) => "integer",
        Some(Value::DoubleValue(_)) => "double",
        Some(Value::ArrayValue(_)) => "array",
        Some(Value::KvlistValue(_)) => "map",
        Some(Value::BytesValue(_)) => "bytes",
        Some(Value::StringValueStrindex(_)) | None => "empty value",
    }
}

pub(crate) fn key_values(kvs: &[KeyValue]) -> impl Iterator<Item = (&str, Option<&AnyValue>)> {
    kvs.iter().map(|kv| (kv.key.as_str(), kv.value.as_ref()))
}

impl Decoder {
    pub(crate) fn with_strict_values(strict_values: bool) -> Self {
        Self {
            strict_values,
            ..Self::default()
        }
    }

    pub(crate) fn err(&self) -> Option<String> {
        self.err.borrow().clone()
    }

    /// Records a failure at `path` unless one is already recorded.
    pub(crate) fn fail(&self, path: &str, msg: fmt::Arguments<'_>) {
        let mut err = self.err.borrow_mut();
        if err.is_none() {
            *err = Some(format!("{path}: {msg}"));
        }
    }

    /// The attribute list `kvs` as an object, failing on duplicate keys.
    pub(crate) fn object<'a>(
        &'a self,
        path: String,
        kvs: impl IntoIterator<Item = (&'a str, Option<&'a AnyValue>)>,
    ) -> Object<'a> {
        let mut o = Object {
            d: self,
            path,
            keys: Vec::new(),
            values: HashMap::new(),
            used: RefCell::new(HashSet::new()),
        };
        for (key, value) in kvs {
            if o.values.contains_key(key) {
                self.fail(&o.path(key), format_args!("duplicate key"));
                continue;
            }
            o.keys.push(key);
            o.values.insert(key, value);
        }
        o
    }

    /// `v` as a map, or a failure and an empty object.
    pub(crate) fn object_value<'a>(&'a self, path: String, v: Option<&'a AnyValue>) -> Object<'a> {
        if let Some(Value::KvlistValue(kvs)) = variant(v) {
            return self.object(path, key_values(&kvs.values));
        }
        self.fail(&path, format_args!("want a map, got {}", kind(v)));
        self.object(path, std::iter::empty())
    }

    /// `v` as a non-empty string.
    pub(crate) fn string_value(&self, path: &str, v: Option<&AnyValue>) -> String {
        let Some(Value::StringValue(s)) = variant(v) else {
            self.fail(path, format_args!("want a string, got {}", kind(v)));
            return String::new();
        };
        if s.is_empty() {
            self.fail(path, format_args!("empty string"));
        }
        s.clone()
    }

    /// `v` as an integer from 0 to 2^53-1. A double is accepted when it holds
    /// such an integer exactly and strict integer decoding is disabled.
    pub(crate) fn uint_value(&self, path: &str, v: Option<&AnyValue>) -> Option<UInt64Value> {
        match variant(v) {
            Some(&Value::IntValue(n)) => {
                if !(0..=MAX_SAFE_INTEGER).contains(&n) {
                    self.fail(path, format_args!("integer {n} out of range"));
                    return None;
                }
                Some(UInt64Value { value: n as u64 })
            }
            Some(&Value::DoubleValue(f)) if !self.strict_values => {
                #[expect(clippy::float_cmp, reason = "an exact integer check")]
                let integral = f == f.trunc();
                if !integral || f < 0.0 || f > MAX_SAFE_INTEGER as f64 {
                    self.fail(path, format_args!("{} is not an integer in range", float(f)));
                    return None;
                }
                Some(UInt64Value { value: f as u64 })
            }
            _ => {
                self.fail(path, format_args!("want an integer, got {}", kind(v)));
                None
            }
        }
    }
}

/// An OTLP map with unique keys whose fields are decoded by name. `done` fails
/// on any field that was not decoded.
pub(crate) struct Object<'a> {
    d: &'a Decoder,
    path: String,
    keys: Vec<&'a str>,
    values: HashMap<&'a str, Option<&'a AnyValue>>,
    used: RefCell<HashSet<&'a str>>,
}

impl<'a> Object<'a> {
    pub(crate) fn decoder(&self) -> &'a Decoder {
        self.d
    }

    pub(crate) fn path(&self, key: &str) -> String {
        if self.path.is_empty() {
            key.to_string()
        } else {
            format!("{}.{key}", self.path)
        }
    }

    pub(crate) fn keys(&self) -> &[&'a str] {
        &self.keys
    }

    pub(crate) fn has(&self, key: &str) -> bool {
        self.values.contains_key(key)
    }

    pub(crate) fn is_used(&self, key: &str) -> bool {
        self.used.borrow().contains(key)
    }

    pub(crate) fn fail(&self, key: &str, msg: fmt::Arguments<'_>) {
        self.d.fail(&self.path(key), msg);
    }

    /// The field `key`, marked decoded. A missing required field fails; a
    /// missing optional field is `None`. Strict decoding rejects present empty values.
    pub(crate) fn value(&self, key: &str, required: bool) -> Option<&'a AnyValue> {
        let Some((&k, &v)) = self.values.get_key_value(key) else {
            if required {
                self.fail(key, format_args!("required field is missing"));
            }
            return None;
        };
        self.used.borrow_mut().insert(k);
        if self.d.strict_values && variant(v).is_none() {
            self.fail(key, format_args!("field has no value"));
        }
        v
    }

    pub(crate) fn string(&self, key: &str, required: bool) -> String {
        match self.value(key, required) {
            Some(v) => self.d.string_value(&self.path(key), Some(v)),
            None => String::new(),
        }
    }

    pub(crate) fn enumeration(&self, key: &str, required: bool, allowed: &[&str]) -> String {
        let s = self.string(key, required);
        if s.is_empty() || allowed.contains(&s.as_str()) {
            return s;
        }
        self.fail(key, format_args!("{} is not one of {}", quote(&s), list(allowed)));
        String::new()
    }

    pub(crate) fn boolean(&self, key: &str) -> Option<bool> {
        let v = self.value(key, true)?;
        if let Some(Value::BoolValue(value)) = variant(Some(v)) {
            return Some(*value);
        }
        self.fail(key, format_args!("want a boolean, got {}", kind(Some(v))));
        None
    }

    pub(crate) fn matching(&self, key: &str, required: bool, pattern: &Pattern) -> String {
        let s = self.string(key, required);
        if !s.is_empty() && !pattern.is_match(&s) {
            self.fail(key, format_args!("{} does not match {pattern}", quote(&s)));
            return String::new();
        }
        s
    }

    pub(crate) fn uint(&self, key: &str, required: bool, minimum: u64) -> Option<UInt64Value> {
        let v = self.value(key, required)?;
        let n = self.d.uint_value(&self.path(key), Some(v))?;
        if n.value < minimum {
            self.fail(key, format_args!("{} is below {minimum}", n.value));
            return None;
        }
        Some(n)
    }

    pub(crate) fn decimal(&self, key: &str, required: bool) -> Option<UInt64Value> {
        let s = self.matching(key, required, &DECIMAL);
        if s.is_empty() {
            return None;
        }
        match s.parse::<u64>() {
            Ok(value) => Some(UInt64Value { value }),
            Err(e) => {
                self.fail(key, format_args!("{e}"));
                None
            }
        }
    }

    pub(crate) fn unix_nano(&self, key: &str, required: bool) -> Option<UInt64Value> {
        let n = self.decimal(key, required)?;
        if n.value > i64::MAX as u64 {
            self.fail(
                key,
                format_args!("{} is beyond the nanosecond time range", n.value),
            );
            return None;
        }
        Some(n)
    }

    pub(crate) fn object(&self, key: &str, required: bool) -> Option<Object<'a>> {
        let v = self.value(key, required)?;
        Some(self.d.object_value(self.path(key), Some(v)))
    }

    /// The field `key` as an array, and whether it is present.
    pub(crate) fn list(&self, key: &str, required: bool) -> (&'a [AnyValue], bool) {
        let Some(v) = self.value(key, required) else {
            return (&[], false);
        };
        if let Some(Value::ArrayValue(a)) = &v.value {
            return (&a.values, true);
        }
        self.fail(key, format_args!("want an array, got {}", kind(Some(v))));
        (&[], true)
    }

    /// Fails on the first field that was not decoded.
    pub(crate) fn done(&self) {
        let used = self.used.borrow();
        if let Some(key) = self.keys.iter().find(|k| !used.contains(*k)) {
            self.d.fail(&self.path(key), format_args!("unknown field"));
        }
    }
}
