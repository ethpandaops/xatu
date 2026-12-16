use anyhow::{Result, bail};
use prost_reflect::{FieldDescriptor, Kind as PKind, MessageDescriptor};

use crate::Kind;

#[derive(Clone, Debug)]
pub(crate) enum VK {
    Str,
    Owned,
    Bytes,
    Num(&'static str),
    Nanos,
    Bool,
    Enum(String),
    Msg(MessageDescriptor),
    Ts,
    Opt(Box<VK>),
    List(Box<VK>),
    Map(bool),
    Raw,
    Struct(Vec<(String, VK)>),
}

#[derive(Clone, Debug)]
pub(crate) struct Val {
    pub(crate) code: String,
    pub(crate) kind: VK,
    pub(crate) alt: Option<String>,
}

impl Val {
    pub(crate) fn new(code: impl Into<String>, kind: VK) -> Self {
        Self {
            code: code.into(),
            kind,
            alt: None,
        }
    }
}

const WRAPPERS: &[(&str, &str)] = &[
    ("google.protobuf.UInt64Value", "u64"),
    ("google.protobuf.UInt32Value", "u32"),
    ("google.protobuf.Int64Value", "i64"),
    ("google.protobuf.Int32Value", "i32"),
    ("google.protobuf.DoubleValue", "f64"),
    ("google.protobuf.FloatValue", "f32"),
    ("google.protobuf.BoolValue", "bool"),
    ("google.protobuf.StringValue", "str"),
    ("google.protobuf.BytesValue", "bytes"),
];

pub(crate) fn wrapper(desc: &MessageDescriptor) -> Option<&'static str> {
    WRAPPERS
        .iter()
        .find(|(n, _)| *n == desc.full_name())
        .map(|(_, t)| *t)
}

const WRAPPER_VALUE: &str = ".map(|v| v.value)";
const WRAPPER_STR: &str = ".map(|v| v.value.as_str())";

fn wrapper_kind(t: &str) -> (VK, &'static str) {
    match t {
        "bool" => (VK::Bool, WRAPPER_VALUE),
        "str" => (VK::Str, WRAPPER_STR),
        "bytes" => (VK::Bytes, ".map(|v| v.value.as_slice())"),
        "u64" => (VK::Num("u64"), WRAPPER_VALUE),
        "u32" => (VK::Num("u32"), WRAPPER_VALUE),
        "i64" => (VK::Num("i64"), WRAPPER_VALUE),
        "i32" => (VK::Num("i32"), WRAPPER_VALUE),
        "f64" => (VK::Num("f64"), WRAPPER_VALUE),
        _ => (VK::Num("f32"), WRAPPER_VALUE),
    }
}

pub(crate) fn to_snake(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if c.is_uppercase() {
            let prev_lower = i > 0 && (chars[i - 1].is_lowercase() || chars[i - 1].is_ascii_digit());
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if i > 0 && (prev_lower || (next_lower && chars[i - 1].is_uppercase())) {
                out.push('_');
            }
            out.extend(c.to_lowercase());
        } else {
            out.push(*c);
        }
    }
    out
}

pub(crate) fn to_camel(s: &str) -> String {
    let mut out = String::new();
    let mut up = true;
    for c in s.chars() {
        if c == '_' {
            up = true;
        } else if up {
            out.extend(c.to_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn rust_path(full_name: &str, package: &str) -> String {
    let rest = full_name
        .strip_prefix(package)
        .map_or(full_name, |r| r.trim_start_matches('.'));
    let mut parts: Vec<String> = package.split('.').map(str::to_string).collect();
    let names: Vec<&str> = rest.split('.').collect();
    for (i, n) in names.iter().enumerate() {
        if i + 1 == names.len() {
            parts.push((*n).to_string());
        } else {
            parts.push(to_snake(n));
        }
    }
    format!("xatu_proto::{}", parts.join("::"))
}

pub(crate) fn rust_field(name: &str) -> String {
    crate::field_name(name)
}

fn scalar(kind: &PKind) -> VK {
    match kind {
        PKind::Double => VK::Num("f64"),
        PKind::Float => VK::Num("f32"),
        PKind::Int32 | PKind::Sint32 | PKind::Sfixed32 => VK::Num("i32"),
        PKind::Int64 | PKind::Sint64 | PKind::Sfixed64 => VK::Num("i64"),
        PKind::Uint32 | PKind::Fixed32 => VK::Num("u32"),
        PKind::Uint64 | PKind::Fixed64 => VK::Num("u64"),
        PKind::Bool => VK::Bool,
        PKind::String => VK::Str,
        PKind::Bytes => VK::Bytes,
        PKind::Enum(e) => VK::Enum(rust_path(e.full_name(), e.package_name())),
        PKind::Message(m) => VK::Msg(m.clone()),
    }
}

fn zero(kind: &VK) -> &'static str {
    match kind {
        VK::Num("f32" | "f64") => "0.0",
        VK::Bool => "false",
        _ => "0",
    }
}

fn is_proto3_optional(fd: &FieldDescriptor) -> bool {
    fd.field_descriptor_proto().proto3_optional()
}

pub(crate) fn snake_name(fd: &FieldDescriptor) -> String {
    if fd.name().chars().any(char::is_uppercase) {
        to_snake(fd.name())
    } else {
        fd.name().to_string()
    }
}

pub(crate) fn find_field(desc: &MessageDescriptor, name: &str) -> Option<FieldDescriptor> {
    desc.get_field_by_name(name)
        .or_else(|| desc.fields().find(|f| snake_name(f) == name))
}

pub(crate) fn access(base: &Val, field: &str) -> Result<Val> {
    let (desc, opt) = match &base.kind {
        VK::Msg(d) => (d.clone(), false),
        VK::Opt(inner) => match inner.as_ref() {
            VK::Msg(d) => (d.clone(), true),
            other => bail!("cannot access `{field}` on {other:?}"),
        },
        other => bail!("cannot access `{field}` on {other:?}"),
    };
    let Some(fd) = find_field(&desc, field) else {
        bail!("{} has no field `{field}`", desc.full_name());
    };
    if fd.containing_oneof().is_some() && !is_proto3_optional(&fd) {
        bail!(
            "{}.{field} is a oneof member (needs a transform)",
            desc.full_name()
        );
    }
    let f = rust_field(&snake_name(&fd));
    let c = &base.code;
    let kind = fd.kind();
    if fd.is_map() {
        let strings = match &kind {
            PKind::Message(entry) => {
                entry.map_entry_key_field().kind() == PKind::String
                    && entry.map_entry_value_field().kind() == PKind::String
            }
            _ => false,
        };
        let code = if opt {
            format!("{c}.map(|x| &x.{f})")
        } else {
            format!("&{c}.{f}")
        };
        return Ok(Val::new(code, VK::Map(strings)));
    }
    if fd.is_list() {
        let elem = match scalar(&kind) {
            VK::Str => VK::Owned,
            other => other,
        };
        let code = if opt {
            format!("{c}.map_or(&[][..], |x| x.{f}.as_slice())")
        } else {
            format!("{c}.{f}.as_slice()")
        };
        return Ok(Val::new(code, VK::List(Box::new(elem))));
    }
    if let PKind::Message(m) = &kind {
        let get = if opt {
            format!("{c}.and_then(|x| x.{f}.as_ref())")
        } else {
            format!("{c}.{f}.as_ref()")
        };
        if let Some(w) = wrapper(m) {
            let (vk, map) = wrapper_kind(w);
            return Ok(Val::new(format!("{get}{map}"), VK::Opt(Box::new(vk))));
        }
        if m.full_name() == "google.protobuf.Timestamp" {
            return Ok(Val::new(get, VK::Opt(Box::new(VK::Ts))));
        }
        return Ok(Val::new(get, VK::Opt(Box::new(VK::Msg(m.clone())))));
    }
    let vk = scalar(&kind);
    if is_proto3_optional(&fd) {
        let code = match (&vk, opt) {
            (VK::Str, false) => format!("{c}.{f}.as_deref()"),
            (VK::Str, true) => format!("{c}.and_then(|x| x.{f}.as_deref())"),
            (_, false) => format!("{c}.{f}"),
            (_, true) => format!("{c}.and_then(|x| x.{f})"),
        };
        return Ok(Val::new(code, VK::Opt(Box::new(vk))));
    }
    let alt =
        (opt && matches!(vk, VK::Num(_) | VK::Bool | VK::Enum(_))).then(|| format!("{c}.map(|x| x.{f})"));
    let code = match (&vk, opt) {
        (VK::Str, false) => format!("{c}.{f}.as_str()"),
        (VK::Str, true) => format!("{c}.map_or(\"\", |x| x.{f}.as_str())"),
        (VK::Bytes, false) => format!("{c}.{f}.as_slice()"),
        (VK::Bytes, true) => format!("{c}.map_or(&[][..], |x| x.{f}.as_slice())"),
        (VK::Bool, true) => format!("{c}.is_some_and(|x| x.{f})"),
        (_, false) => format!("{c}.{f}"),
        (_, true) => format!("{c}.map_or({}, |x| x.{f})", zero(&vk)),
    };
    let mut v = Val::new(code, vk);
    v.alt = alt;
    Ok(v)
}

fn numbered(v: &Val) -> Option<Val> {
    if let VK::Opt(inner) = &v.kind
        && let VK::Msg(d) = inner.as_ref()
        && find_field(d, "number").is_some()
    {
        return access(v, "number").ok();
    }
    None
}

fn simplify_map(code: &str, conv: &str) -> String {
    if conv == "v" {
        code.to_string()
    } else if let Some(f) = conv.strip_suffix("(v)")
        && f.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
    {
        format!("{code}.map({f})")
    } else {
        format!("{code}.map(|v| {conv})")
    }
}

pub(crate) fn convert(v: &Val, target: &Kind) -> Result<String> {
    if matches!(v.kind, VK::Raw) {
        return Ok(v.code.clone());
    }
    if let Some(n) = numbered(v) {
        return convert(&n, target);
    }
    if let Kind::Nullable(inner) = target {
        return nullable(v, inner);
    }
    scalar_conv(&v.code, &v.kind, target)
}

fn nullable(v: &Val, inner: &Kind) -> Result<String> {
    if let Some(alt) = &v.alt {
        return Ok(simplify_map(alt, &scalar_conv("v", &v.kind, inner)?));
    }
    let c = &v.code;
    match (&v.kind, inner) {
        (VK::Str, Kind::Ipv6) => Ok(format!("normalize_ip_to_ipv6_nullable({c})")),
        (VK::Opt(k), _) => Ok(simplify_map(c, &scalar_conv("v", k, inner)?)),
        (VK::Str, _) => Ok(simplify_map(
            &format!("nonempty({c})"),
            &scalar_conv("v", &VK::Str, inner)?,
        )),
        (VK::Owned, _) => Ok(simplify_map(
            &format!("Some({c}).filter(|s: &String| !s.is_empty())"),
            &scalar_conv("v", &VK::Owned, inner)?,
        )),
        (k, _) => Ok(format!("Some({})", scalar_conv(c, k, inner)?)),
    }
}

fn scalar_conv(c: &str, kind: &VK, target: &Kind) -> Result<String> {
    Ok(match (kind, target) {
        (VK::Raw, _)
        | (VK::Bool, Kind::Scalar("bool"))
        | (VK::Str | VK::Bytes | VK::Owned, Kind::Str | Kind::Fixed(_))
        | (VK::Map(true), Kind::Map("String", "String")) => c.to_string(),
        (VK::Opt(inner), Kind::DateTime | Kind::DateTime64(_)) if matches!(inner.as_ref(), VK::Ts) => {
            c.to_string()
        }
        (VK::Num(s), Kind::Scalar(t)) if s == t => c.to_string(),
        (VK::Num(_), Kind::Scalar("bool")) => format!("{c} != 0"),
        (VK::Num(_) | VK::Enum(_), Kind::Scalar(t)) => format!("{c} as {t}"),
        (VK::Num(_), Kind::Str | Kind::Fixed(_)) => format!("{c}.to_string()"),
        (VK::Num(_), Kind::DateTime) => format!("{c} as i64"),
        (VK::Num(_), Kind::U256) => format!("ruint::aliases::U256::from({c})"),
        (VK::Bool, Kind::Scalar(t)) => format!("u8::from({c}) as {t}"),
        (VK::Str, Kind::Ipv6) => format!("normalize_ip_to_ipv6({c})"),
        (VK::Str, Kind::Ipv4) => format!("parse_ipv4({c})"),
        (VK::Str, Kind::Uuid) => format!("parse_uuid({c})"),
        (VK::Enum(path), Kind::Str | Kind::Fixed(_)) => {
            format!(
                "{path}::try_from({c}).map_or_else(|_| ({c}).to_string(), |e| e.as_str_name().to_string())"
            )
        }
        (VK::Ts, Kind::DateTime | Kind::DateTime64(_)) => format!("Some({c})"),
        (VK::Nanos, Kind::DateTime64(_)) => format!("UnixNanos({c})"),
        (VK::Opt(inner), Kind::Str | Kind::Fixed(_))
            if matches!(inner.as_ref(), VK::Num(_) | VK::Enum(_)) =>
        {
            format!(
                "{c}.map(|v| {}).unwrap_or_default()",
                scalar_conv("v", inner, target)?
            )
        }
        (VK::Opt(inner), _) => scalar_conv(&or_default(c, inner), inner, target)?,
        (VK::List(elem), Kind::Arr(e)) => list_conv(c, elem, e)?,
        (k, t) => bail!("no conversion from {k:?} to {t:?}"),
    })
}

fn or_default(c: &str, inner: &VK) -> String {
    let wrapped = c.strip_suffix(WRAPPER_VALUE);
    match (wrapped, inner) {
        (Some(base), VK::Num(t @ ("u64" | "u32" | "i64" | "i32"))) => format!("{t}v({base})"),
        (Some(base), VK::Bool) => format!("boolv({base})"),
        _ => match c.strip_suffix(WRAPPER_STR) {
            Some(base) if matches!(inner, VK::Str) => format!("strv({base})"),
            _ => format!("{c}.unwrap_or_default()"),
        },
    }
}

fn list_conv(c: &str, elem: &VK, e: &str) -> Result<String> {
    Ok(match elem {
        VK::Num(s) if *s == e => c.to_string(),
        VK::Num(_) => format!("{c}.iter().map(|v| *v as {e}).collect::<Vec<_>>()"),
        VK::Bool if e == "bool" => c.to_string(),
        VK::Opt(k) if matches!(k.as_ref(), VK::Num(s) if e == format!("Option<{s}>")) => c.to_string(),
        VK::Opt(k) if matches!(k.as_ref(), VK::Owned) && e == "Option<String>" => c.to_string(),
        VK::Owned if e == "String" || e.starts_with("FixedOwned") => c.to_string(),
        VK::Msg(d) => match wrapper(d) {
            Some("str") => format!("{c}.iter().map(|v| v.value.clone()).collect::<Vec<_>>()"),
            Some(w) if w == e => format!("{c}.iter().map(|v| v.value).collect::<Vec<_>>()"),
            Some(_) => format!("{c}.iter().map(|v| v.value as {e}).collect::<Vec<_>>()"),
            None => bail!("no list conversion from {} to Array({e})", d.full_name()),
        },
        other => bail!("no list conversion from {other:?} to Array({e})"),
    })
}

pub(crate) fn present(v: &Val) -> String {
    let m = missing(v);
    if let Some(base) = m.strip_suffix(".is_none()") {
        format!("{base}.is_some()")
    } else if let Some(base) = m.strip_suffix(".is_empty()") {
        format!("!{base}.is_empty()")
    } else {
        format!("!({m})")
    }
}

pub(crate) fn missing(v: &Val) -> String {
    let c = v.code.strip_suffix(".as_str()").unwrap_or(&v.code);
    match &v.kind {
        VK::Opt(_) => {
            let c = c
                .strip_suffix(WRAPPER_VALUE)
                .or_else(|| c.strip_suffix(WRAPPER_STR))
                .unwrap_or(c);
            format!("{c}.is_none()")
        }
        VK::Str | VK::Bytes | VK::Owned | VK::List(_) | VK::Map(_) => format!("{c}.is_empty()"),
        VK::Bool => format!("!{c}"),
        VK::Num(_) | VK::Nanos | VK::Enum(_) => format!("{c} == {}", zero(&v.kind)),
        VK::Ts | VK::Msg(_) | VK::Raw | VK::Struct(_) => "false".to_string(),
    }
}

fn has_message_field(desc: &MessageDescriptor, name: &str) -> Option<MessageDescriptor> {
    match find_field(desc, name)?.kind() {
        PKind::Message(m) => Some(m),
        _ => None,
    }
}

/// Resolves a telemetry time to its Unix nanoseconds: a `Time` (`unix_ns`,
/// NULL when unset), a `Point` (its time's `unix_ns`, zero when the time has
/// none, NULL without a time), a message holding either as `at`, or a
/// `*_unix_ns` wrapper.
pub(crate) fn telemetry_time(v: &Val) -> Option<Val> {
    let c = &v.code;
    let VK::Opt(inner) = &v.kind else {
        return None;
    };
    let d = match inner.as_ref() {
        VK::Num("u64") => return Some(Val::new(c.clone(), VK::Opt(Box::new(VK::Nanos)))),
        VK::Msg(d) => d,
        _ => return None,
    };
    let nanos = VK::Opt(Box::new(VK::Nanos));
    if has_message_field(d, "unix_ns").is_some_and(|m| wrapper(&m) == Some("u64")) {
        return Some(Val::new(
            format!("{c}.and_then(|x| x.unix_ns.as_ref()).map(|v| v.value)"),
            nanos,
        ));
    }
    if has_message_field(d, "time")
        .and_then(|t| has_message_field(&t, "unix_ns"))
        .is_some_and(|m| wrapper(&m) == Some("u64"))
    {
        return Some(Val::new(
            format!("{c}.and_then(|x| x.time.as_ref()).map(|t| t.unix_ns.as_ref().map_or(0, |v| v.value))"),
            nanos,
        ));
    }
    if has_message_field(d, "at").is_some() {
        return telemetry_time(&access(v, "at").ok()?);
    }
    None
}

/// A condition that holds when any `*unix_ns` wrapper reachable from `code`
/// (a `&` of `desc`) exceeds `i64::MAX`, or `None` when `desc` has none.
pub(crate) fn unix_ns_overflow(desc: &MessageDescriptor, code: &str, depth: usize) -> Option<String> {
    if depth > 8 {
        return None;
    }
    let mut conds = Vec::new();
    for fd in desc.fields() {
        let PKind::Message(m) = fd.kind() else {
            continue;
        };
        if fd.is_map() {
            continue;
        }
        let f = rust_field(&snake_name(&fd));
        if fd.is_list() {
            if let Some(inner) = unix_ns_overflow(&m, &format!("y{depth}"), depth + 1) {
                conds.push(format!("{code}.{f}.iter().any(|y{depth}| {inner})"));
            }
        } else if wrapper(&m) == Some("u64") && fd.name().ends_with("unix_ns") {
            conds.push(format!(
                "{code}.{f}.as_ref().is_some_and(|v| v.value > i64::MAX as u64)"
            ));
        } else if let Some(inner) = unix_ns_overflow(&m, &format!("x{depth}"), depth + 1) {
            conds.push(format!("{code}.{f}.as_ref().is_some_and(|x{depth}| {inner})"));
        }
    }
    (!conds.is_empty()).then(|| conds.join(" || "))
}
