use anyhow::{Result, bail};

use crate::value::{VK, Val};

#[derive(Clone, Copy, Debug)]
pub(crate) enum P {
    Str,
    U64,
    Bool,
    Any,
}

pub(crate) struct Func {
    pub(crate) params: &'static [P],
    pub(crate) ret: fn() -> VK,
    pub(crate) fallible: Option<&'static str>,
    pub(crate) call: &'static str,
}

fn owned() -> VK {
    VK::Owned
}
fn str_() -> VK {
    VK::Str
}
fn u64_() -> VK {
    VK::Num("u64")
}
fn f64_() -> VK {
    VK::Num("f64")
}
fn u32_() -> VK {
    VK::Num("u32")
}
fn i64_() -> VK {
    VK::Num("i64")
}
fn u128_() -> VK {
    VK::Num("u128")
}
fn bool_() -> VK {
    VK::Bool
}
fn raw() -> VK {
    VK::Raw
}
fn opt_u32() -> VK {
    VK::Opt(Box::new(VK::Num("u32")))
}
fn opt_i64() -> VK {
    VK::Opt(Box::new(VK::Num("i64")))
}
fn opt_u64() -> VK {
    VK::Opt(Box::new(VK::Num("u64")))
}
fn opt_u128() -> VK {
    VK::Opt(Box::new(VK::Num("u128")))
}
fn opt_str() -> VK {
    VK::Opt(Box::new(VK::Str))
}
fn topic() -> VK {
    VK::Struct(
        ["layer", "fork_digest_value", "name", "encoding"]
            .iter()
            .map(|n| ((*n).to_string(), VK::Str))
            .collect(),
    )
}
fn agent() -> VK {
    VK::Struct(
        [
            "implementation",
            "version",
            "version_major",
            "version_minor",
            "version_patch",
            "platform",
        ]
        .iter()
        .map(|n| ((*n).to_string(), VK::Owned))
        .collect(),
    )
}

fn multiaddr() -> VK {
    VK::Struct(vec![
        ("protocol".to_string(), VK::Str),
        ("ip".to_string(), VK::Raw),
        ("transport_protocol".to_string(), VK::Str),
        ("port".to_string(), VK::Opt(Box::new(VK::Num("u16")))),
    ])
}

fn client() -> VK {
    let mut members = vec![("implementation".to_string(), VK::Owned)];
    for n in ["version", "version_major", "version_minor", "version_patch"] {
        members.push((n.to_string(), VK::Str));
    }
    VK::Struct(members)
}

pub(crate) fn lookup(name: &str) -> Option<Func> {
    let f = |params, ret, fallible: bool, call| Func {
        params,
        ret,
        fallible: fallible.then_some("Other"),
        call,
    };
    let invalid = |params, ret, call| Func {
        params,
        ret,
        fallible: Some("Invalid"),
        call,
    };
    Some(match name {
        "str" => f(&[P::Str], str_, false, "{0}"),
        "eq_fold" => f(&[P::Str, P::Str], bool_, false, "{0}.eq_ignore_ascii_case({1})"),
        "eq" => f(&[P::Str, P::Str], bool_, false, "{0}.eq({1})"),
        "not" => f(&[P::Bool], bool_, false, "!{0}"),
        "first_nonempty" => f(&[P::Str, P::Str], str_, false, "first_nonempty({0}, {1})"),
        "u128" => f(&[P::Str], u128_, true, "parse_u128({0})"),
        "u128_invalid" => invalid(&[P::Str], u128_, "parse_u128({0})"),
        "graffiti_text_invalid" => invalid(&[P::Str], owned, "graffiti_text_strict({0})"),
        "u64_digits" => f(&[P::Str], u64_, false, "u64_digits({0})"),
        "popcount" => f(&[P::Str], u32_, false, "popcount({0})"),
        "u128_or_null" => f(
            &[P::Str],
            opt_u128,
            false,
            "nonempty({0}).and_then(|s| parse_u128(s).ok())",
        ),
        "u256" => f(&[P::Str], raw, true, "parse_u256({0})"),
        "u256_invalid" => invalid(&[P::Str], raw, "parse_u256({0})"),
        "hex_null" => f(&[P::Any], opt_str, false, "{0}.filter(|v| *v != \"0x\")"),
        "nonempty_opt" => f(&[P::Any], opt_str, false, "{0}.filter(|v| !v.is_empty())"),
        "u256_list" => invalid(&[P::Any], raw, "u256_list(&{0})"),
        "parse_u32" => f(&[P::Str], opt_u32, false, "parse_u32_strict({0})"),
        "u8s_saturating" => f(
            &[P::Any],
            raw,
            false,
            "{0}.iter().map(|i| i.value.min(255) as u8).collect::<Vec<u8>>()",
        ),
        "u32s" => f(&[P::Any], raw, false, "wrapped_u32s({0})"),
        "builder_index" => f(&[P::Any], opt_u64, false, "{0}.and_then(nullable_builder_index)"),
        "fee_cap" => f(
            &[P::Any, P::Any, P::Any],
            opt_u64,
            false,
            "fee_cap({0}, {1}, {2})",
        ),
        "seahash" => f(&[P::Str], i64_, false, "seahash_i64({0})"),
        "sum_value" => f(&[P::Any], f64_, false, "sum_value({0})"),
        "sum_value_int" => f(&[P::Any], opt_i64, false, "sum_value_int({0})"),
        "gauge_value" => f(&[P::Any], f64_, false, "gauge_value({0})"),
        "peer_key" => f(&[P::Str, P::Str], i64_, false, "peer_key({0}, {1})"),
        "network_name" => f(&[], str_, false, "network_name(event)"),
        "topic" => f(&[P::Str], topic, false, "parse_topic({0})"),
        "len" => f(&[P::Any], u64_, false, "({0}.len() as u64)"),
        "depth_map" => f(&[P::Any], raw, false, "depth_map({0})"),
        "agent" => f(&[P::Str], agent, false, "parse_agent_version({0})"),
        "multiaddr" => f(&[P::Str], multiaddr, false, "parse_multiaddr({0})"),
        "consensus_client" => f(&[P::Str], client, false, "parse_consensus_client({0})"),
        "execution_client" => f(&[P::Str], client, false, "parse_execution_client({0})"),
        "csv" => f(
            &[P::Str],
            raw,
            false,
            "nonempty({0}).map_or_else(Vec::new, |s| s.split(',').map(str::to_string).collect::<Vec<_>>())",
        ),
        "validator_aggregates" => f(
            &[P::Any],
            raw,
            false,
            "{0}.iter().map(|agg| wrapped_u32s(&agg.validators)).collect::<Vec<_>>()",
        ),
        "conn_direction" => f(&[P::Any], str_, false, "conn_direction({0})"),
        "ns_to_ms" => f(&[P::Any], raw, false, "{0}.map(|v| v / 1_000_000)"),
        "peer_key_or_zero" => f(&[P::Str, P::Str], i64_, false, "peer_key_or_zero({0}, {1})"),
        "rpc_key" => f(
            &[P::Str, P::Str, P::Any, P::Any],
            i64_,
            false,
            "rpc_key({0}, {1}, {2}, {3})",
        ),
        "rpc_root_key" => f(&[P::Str], i64_, false, "rpc_root_key({0})"),
        "seahash_or_zero" => f(&[P::Str], i64_, false, "seahash_or_zero({0})"),
        "nonzero_string" => f(&[P::U64], owned, false, "nonzero_string({0})"),
        "latency_dec" => f(
            &[P::Any],
            raw,
            false,
            "{0}.map_or(0, |l| (l * 1_000_000f32) as i64)",
        ),
        _ => return None,
    })
}

pub(crate) fn coerce(v: &Val, p: P) -> Result<String> {
    let c = &v.code;
    Ok(match (p, &v.kind) {
        (P::Any, _) | (P::Str, VK::Str) | (P::U64, VK::Num("u64")) | (P::Bool, VK::Bool) => c.clone(),
        (P::Str, VK::Owned) => format!("{c}.as_str()"),
        (P::Str, VK::Opt(k)) if matches!(k.as_ref(), VK::Str) => format!("{c}.unwrap_or(\"\")"),
        (P::Str, VK::Opt(k)) if matches!(k.as_ref(), VK::Owned) => format!("{c}.as_deref().unwrap_or(\"\")"),
        (P::U64, VK::Num(_)) => format!("({c} as u64)"),
        (P::U64, VK::Opt(k)) if matches!(k.as_ref(), VK::Num(_)) => {
            format!("({c}.unwrap_or_default() as u64)")
        }
        (P::Bool, VK::Opt(k)) if matches!(k.as_ref(), VK::Bool) => format!("{c}.unwrap_or(false)"),
        (p, k) => bail!("cannot pass {k:?} as {p:?}"),
    })
}
