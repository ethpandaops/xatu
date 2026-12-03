// Lighthouse's `get_debug_fork_choice` drops the per-node `extra_data` the xatu proto carries and has
// no v2 endpoint, so the JSON is decoded here.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;
use serde_json::Value;
use xatu_proto::{
    Timestamp,
    pbjson_types::{UInt32Value, UInt64Value},
    xatu::{
        DebugForkChoiceReorgV2,
        client_meta::{
            AdditionalData, AdditionalEthV1DebugForkChoiceReOrgV2Data, AdditionalEthV1DebugForkChoiceV2Data,
            ForkChoiceSnapshotV2,
        },
        decorated_event::Data,
        eth::v1 as ev1,
        event::Name,
    },
};

use crate::{events::Converted, wallclock::Wallclock};

const V2_RETRY_INTERVAL: Duration = Duration::from_secs(3600);

#[derive(Clone)]
pub(crate) struct Snapshot {
    pub(crate) data: ev1::ForkChoiceV2,
    pub(crate) request_slot: u64,
    pub(crate) request_epoch: u64,
    pub(crate) request_at: SystemTime,
    pub(crate) request_duration: Duration,
}

impl Snapshot {
    pub(crate) fn additional(&self, w: &Wallclock) -> ForkChoiceSnapshotV2 {
        let slot_start = w.slot_start(self.request_slot);
        ForkChoiceSnapshotV2 {
            request_epoch: Some(w.epoch_v2(self.request_epoch)),
            request_slot: Some(w.slot_v2(self.request_slot, true)),
            requested_at_slot_start_diff_ms: Some(UInt64Value {
                value: crate::wallclock::millis_since(self.request_at, slot_start),
            }),
            request_duration_ms: Some(UInt64Value {
                value: self.request_duration.as_millis() as u64,
            }),
            timestamp: Some(Timestamp::from(self.request_at)),
        }
    }

    pub(crate) fn converted(&self, w: &Wallclock) -> Converted {
        Converted {
            name: Name::BeaconApiEthV1DebugForkChoiceV2,
            data: Data::EthV1ForkChoiceV2(self.data.clone()),
            extra: Some(AdditionalData::EthV1DebugForkChoiceV2(
                AdditionalEthV1DebugForkChoiceV2Data {
                    snapshot: Some(self.additional(w)),
                },
            )),
        }
    }
}

pub(crate) fn reorg_converted(
    w: &Wallclock,
    before: Option<&Snapshot>,
    after: &Snapshot,
    event: ev1::EventChainReorgV2,
) -> Converted {
    Converted {
        name: Name::BeaconApiEthV1DebugForkChoiceReorgV2,
        data: Data::EthV1ForkChoiceReorgV2(DebugForkChoiceReorgV2 {
            before: before.map(|b| b.data.clone()),
            after: Some(after.data.clone()),
            event: Some(event),
        }),
        extra: Some(AdditionalData::EthV1DebugForkChoiceReorgV2(
            AdditionalEthV1DebugForkChoiceReOrgV2Data {
                before: before.map(|b| b.additional(w)),
                after: Some(after.additional(w)),
            },
        )),
    }
}

pub(crate) struct ForkChoice {
    pub(crate) latest: Mutex<Option<Arc<Snapshot>>>,
    v2_retry_at: AtomicI64,
}

impl ForkChoice {
    pub(crate) fn new() -> Self {
        Self {
            latest: Mutex::new(None),
            v2_retry_at: AtomicI64::new(0),
        }
    }

    pub(crate) fn latest(&self) -> Option<Arc<Snapshot>> {
        self.latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set_latest(&self, s: Arc<Snapshot>) {
        *self
            .latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(s);
    }

    pub(crate) async fn fetch(&self, beacon: &crate::beacon::BeaconNode) -> Result<ev1::ForkChoiceV2> {
        let now_ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as i64;
        if now_ns >= self.v2_retry_at.load(Ordering::Relaxed) {
            match beacon
                .client
                .get_response(beacon.url("/eth/v2/debug/fork_choice"), |b| {
                    b.header("Accept", "application/json")
                })
                .await
            {
                Ok(rsp) => {
                    let body: Value = rsp.json().await?;
                    match parse_v2(body) {
                        Ok(f) => return Ok(f),
                        Err(e) => {
                            self.v2_retry_at
                                .store(now_ns + V2_RETRY_INTERVAL.as_nanos() as i64, Ordering::Relaxed);
                            tracing::warn!(module = "sentry", error = %e, retry_in = V2_RETRY_INTERVAL.as_nanos() as u64, "Beacon node's v2 fork choice does not follow the spec, using v1");
                        }
                    }
                }
                Err(e) => {
                    let unsupported = e
                        .status()
                        .is_some_and(|s| matches!(s.as_u16(), 400 | 404 | 405 | 501));
                    if unsupported {
                        self.v2_retry_at
                            .store(now_ns + V2_RETRY_INTERVAL.as_nanos() as i64, Ordering::Relaxed);
                        tracing::debug!(module = "sentry", error = %e, "Beacon node does not support the v2 fork choice endpoint, using v1");
                    } else {
                        tracing::warn!(module = "sentry", error = %e, "Failed to fetch v2 fork choice, falling back to v1 for this fetch");
                    }
                }
            }
        }
        let body: Value = beacon.get_json("/eth/v1/debug/fork_choice").await?;
        parse_v1(body)
    }
}

fn canonical(v: Value) -> Value {
    match v {
        Value::Object(m) => {
            let sorted: BTreeMap<String, Value> = m.into_iter().map(|(k, v)| (k, canonical(v))).collect();
            Value::Object(sorted.into_iter().collect())
        }
        Value::Array(a) => Value::Array(a.into_iter().map(canonical).collect()),
        other => other,
    }
}

fn marshal(map: Option<serde_json::Map<String, Value>>) -> String {
    match map {
        None => "null".to_string(),
        Some(m) => canonical(Value::Object(m)).to_string(),
    }
}

fn marshal_top(map: Option<serde_json::Map<String, Value>>) -> String {
    match map {
        Some(m) if !m.is_empty() => canonical(Value::Object(m)).to_string(),
        _ => String::new(),
    }
}

fn u64_str(v: &str) -> Result<u64> {
    v.parse().map_err(|_| anyhow!("invalid number {v}"))
}

fn root(s: &str) -> Result<String> {
    let bytes =
        hex::decode(s.strip_prefix("0x").unwrap_or(s)).map_err(|e| anyhow!("invalid root {s}: {e}"))?;
    let out: [u8; 32] = bytes
        .try_into()
        .map_err(|b: Vec<u8>| anyhow!("incorrect length {} for root", b.len()))?;
    Ok(crate::hexfmt::prefixed(&out))
}

fn v1_parent_root(s: Option<&str>) -> Result<String> {
    match s {
        None | Some("" | "0x") => Ok(crate::hexfmt::prefixed(&[0u8; 32])),
        Some(s) => root(s),
    }
}

#[derive(Deserialize)]
struct CheckpointJson {
    epoch: String,
    root: String,
}

fn checkpoint(c: &CheckpointJson) -> Result<ev1::CheckpointV2> {
    Ok(ev1::CheckpointV2 {
        epoch: Some(UInt64Value {
            value: u64_str(&c.epoch)?,
        }),
        root: root(&c.root)?,
    })
}

const VALIDITIES: &[&str] = &["unknown", "invalid", "valid", "optimistic", "not_yet_revealed"];

fn validity(raw: &str, extra: &mut Option<serde_json::Map<String, Value>>) -> String {
    let lower = raw.to_lowercase();
    if VALIDITIES.contains(&lower.as_str()) {
        return lower;
    }
    let m = extra.get_or_insert_with(serde_json::Map::new);
    m.entry("validity")
        .or_insert_with(|| Value::String(raw.to_string()));
    "unknown".to_string()
}

fn payload_status_from_extra(extra: Option<&serde_json::Map<String, Value>>) -> Option<u32> {
    match extra?.get("payload_status")? {
        Value::String(s) => match s.as_str() {
            "EMPTY" | "empty" | "0" => Some(0),
            "FULL" | "full" | "1" => Some(1),
            "PENDING" | "pending" | "2" => Some(2),
            _ => None,
        },
        Value::Number(n) => n.as_f64().filter(|v| (0.0..=2.0).contains(v)).map(|v| v as u32),
        _ => None,
    }
}

#[derive(Deserialize)]
struct NodeV1 {
    slot: String,
    block_root: String,
    #[serde(default)]
    parent_root: Option<String>,
    justified_epoch: String,
    finalized_epoch: String,
    weight: String,
    validity: String,
    execution_block_hash: String,
    #[serde(default)]
    extra_data: Option<serde_json::Map<String, Value>>,
}

#[derive(Deserialize)]
struct ForkChoiceV1 {
    justified_checkpoint: CheckpointJson,
    finalized_checkpoint: CheckpointJson,
    fork_choice_nodes: Vec<NodeV1>,
    #[serde(default)]
    extra_data: Option<serde_json::Map<String, Value>>,
}

pub(crate) fn parse_v1(body: Value) -> Result<ev1::ForkChoiceV2> {
    let f: ForkChoiceV1 = serde_json::from_value(body)?;
    let mut nodes = Vec::with_capacity(f.fork_choice_nodes.len());
    for n in f.fork_choice_nodes {
        let mut extra = n.extra_data;
        if n.validity.is_empty() {
            bail!("validity missing");
        }
        let validity = validity(&n.validity, &mut extra);
        let payload_status = payload_status_from_extra(extra.as_ref());
        nodes.push(ev1::ForkChoiceNodeV2 {
            slot: Some(UInt64Value {
                value: u64_str(&n.slot)?,
            }),
            block_root: root(&n.block_root)?,
            parent_root: v1_parent_root(n.parent_root.as_deref())?,
            justified_epoch: Some(UInt64Value {
                value: u64_str(&n.justified_epoch)?,
            }),
            finalized_epoch: Some(UInt64Value {
                value: u64_str(&n.finalized_epoch)?,
            }),
            weight: Some(UInt64Value {
                value: u64_str(&n.weight)?,
            }),
            validity,
            execution_block_hash: root(&n.execution_block_hash)?,
            extra_data: marshal(extra),
            payload_status: payload_status.map(|value| UInt32Value { value }),
            ..Default::default()
        });
    }
    Ok(ev1::ForkChoiceV2 {
        justified_checkpoint: Some(checkpoint(&f.justified_checkpoint)?),
        finalized_checkpoint: Some(checkpoint(&f.finalized_checkpoint)?),
        fork_choice_nodes: nodes,
        extra_data: marshal_top(f.extra_data),
    })
}

#[derive(Deserialize)]
struct NodeV2 {
    slot: String,
    block_root: String,
    payload_status: String,
    parent_root: String,
    #[serde(default)]
    parent_payload_status: Option<String>,
    justified_checkpoint: CheckpointJson,
    finalized_checkpoint: CheckpointJson,
    weight: String,
    validity: String,
    execution_block_hash: String,
    payload_attester_count: String,
    payload_availability_yes_count: String,
    payload_data_availability_yes_count: String,
    extra_data: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
struct ForkChoiceV2Json {
    justified_checkpoint: CheckpointJson,
    finalized_checkpoint: CheckpointJson,
    fork_choice_nodes: Vec<NodeV2>,
    extra_data: serde_json::Map<String, Value>,
}

fn payload_status(s: &str) -> Result<u32> {
    match s {
        "empty" => Ok(0),
        "full" => Ok(1),
        "pending" => Ok(2),
        other => bail!("unrecognised fork choice payload status: {other}"),
    }
}

pub(crate) fn parse_v2(mut body: Value) -> Result<ev1::ForkChoiceV2> {
    let data = body
        .get_mut("data")
        .map(Value::take)
        .ok_or_else(|| anyhow!("fork choice data missing"))?;
    let f: ForkChoiceV2Json = serde_json::from_value(data)?;
    let mut nodes = Vec::with_capacity(f.fork_choice_nodes.len());
    for n in f.fork_choice_nodes {
        let mut extra = Some(n.extra_data);
        let validity = validity(&n.validity, &mut extra);
        let justified = checkpoint(&n.justified_checkpoint)?;
        let finalized = checkpoint(&n.finalized_checkpoint)?;
        nodes.push(ev1::ForkChoiceNodeV2 {
            slot: Some(UInt64Value {
                value: u64_str(&n.slot)?,
            }),
            block_root: root(&n.block_root)?,
            parent_root: root(&n.parent_root)?,
            justified_epoch: justified.epoch,
            finalized_epoch: finalized.epoch,
            justified_checkpoint: Some(justified),
            finalized_checkpoint: Some(finalized),
            weight: Some(UInt64Value {
                value: u64_str(&n.weight)?,
            }),
            validity,
            execution_block_hash: root(&n.execution_block_hash)?,
            extra_data: marshal(extra),
            payload_attester_count: Some(UInt64Value {
                value: u64_str(&n.payload_attester_count)?,
            }),
            payload_availability_yes_count: Some(UInt64Value {
                value: u64_str(&n.payload_availability_yes_count)?,
            }),
            payload_data_availability_yes_count: Some(UInt64Value {
                value: u64_str(&n.payload_data_availability_yes_count)?,
            }),
            payload_status: Some(UInt32Value {
                value: payload_status(&n.payload_status)?,
            }),
            parent_payload_status: n
                .parent_payload_status
                .as_deref()
                .map(payload_status)
                .transpose()?
                .map(|value| UInt32Value { value }),
        });
    }
    Ok(ev1::ForkChoiceV2 {
        justified_checkpoint: Some(checkpoint(&f.justified_checkpoint)?),
        finalized_checkpoint: Some(checkpoint(&f.finalized_checkpoint)?),
        fork_choice_nodes: nodes,
        extra_data: marshal_top(Some(f.extra_data)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_nodes_keep_sorted_extra_data_and_payload_status() {
        let body = serde_json::json!({
            "justified_checkpoint": {"epoch": "1", "root": "0x01"},
            "finalized_checkpoint": {"epoch": "0", "root": format!("0x{}", "00".repeat(32))},
            "fork_choice_nodes": [{
                "slot": "5", "block_root": format!("0x{}", "aa".repeat(32)), "parent_root": "",
                "justified_epoch": "1", "finalized_epoch": "0", "weight": "7", "validity": "VALID",
                "execution_block_hash": format!("0x{}", "bb".repeat(32)),
                "extra_data": {"z": 1, "a": {"y": 2, "b": 3}, "payload_status": "FULL"}
            }, {
                "slot": "6", "block_root": format!("0x{}", "cc".repeat(32)), "parent_root": format!("0x{}", "aa".repeat(32)),
                "justified_epoch": "1", "finalized_epoch": "0", "weight": "0", "validity": "weird",
                "execution_block_hash": format!("0x{}", "00".repeat(32))
            }]
        });
        let body = {
            let mut b = body;
            b["justified_checkpoint"]["root"] = Value::String(format!("0x{}", "11".repeat(32)));
            b
        };
        let f = parse_v1(body).unwrap();
        assert_eq!(f.extra_data, "");
        let n = &f.fork_choice_nodes[0];
        assert_eq!(n.validity, "valid");
        assert_eq!(
            n.extra_data,
            r#"{"a":{"b":3,"y":2},"payload_status":"FULL","z":1}"#
        );
        assert_eq!(n.payload_status.unwrap().value, 1);
        assert_eq!(n.parent_root, format!("0x{}", "00".repeat(32)));
        let n = &f.fork_choice_nodes[1];
        assert_eq!(n.validity, "unknown");
        assert_eq!(n.extra_data, r#"{"validity":"weird"}"#);
    }

    fn hash(byte: &str) -> String {
        format!("0x{}", byte.repeat(32))
    }

    fn lighthouse_node(slot: &str, block: &str, parent: Option<&str>, best_child: Option<&str>) -> Value {
        serde_json::json!({
            "slot": slot,
            "block_root": hash(block),
            "parent_root": parent.map(hash),
            "justified_epoch": "100",
            "finalized_epoch": "99",
            "weight": "0",
            "validity": "valid",
            "execution_block_hash": hash("ee"),
            "extra_data": {
                "target_root": hash("01"),
                "justified_root": hash("02"),
                "finalized_root": hash("03"),
                "unrealized_justified_root": null,
                "unrealized_finalized_root": null,
                "unrealized_justified_epoch": null,
                "unrealized_finalized_epoch": null,
                "execution_status": "valid",
                "best_child": best_child.map(hash),
                "best_descendant": best_child.map(hash)
            }
        })
    }

    #[test]
    fn v1_accepts_lighthouse_null_parent_root_and_extra_data() {
        let body = serde_json::json!({
            "justified_checkpoint": {"epoch": "100", "root": hash("02")},
            "finalized_checkpoint": {"epoch": "99", "root": hash("03")},
            "fork_choice_nodes": [
                lighthouse_node("3168", "aa", None, Some("bb")),
                lighthouse_node("3169", "bb", Some("aa"), None),
            ]
        });
        let f = parse_v1(body).unwrap();
        let root = &f.fork_choice_nodes[0];
        assert_eq!(root.parent_root, hash("00"));
        assert_eq!(root.payload_status, None);
        let leaf = &f.fork_choice_nodes[1];
        assert_eq!(leaf.parent_root, hash("aa"));
        assert_eq!(
            leaf.extra_data,
            format!(
                r#"{{"best_child":null,"best_descendant":null,"execution_status":"valid","finalized_root":"{}","justified_root":"{}","target_root":"{}","unrealized_finalized_epoch":null,"unrealized_finalized_root":null,"unrealized_justified_epoch":null,"unrealized_justified_root":null}}"#,
                hash("03"),
                hash("02"),
                hash("01")
            )
        );
    }

    #[test]
    fn v1_accepts_nimbus_top_level_extra_data_and_zero_parent_root() {
        let finalized = "0x09620a5928af09fd98430dfac2acf4c7b6918d6614f78813d4af631d8da1d003";
        let child = "0x1a6bd9a66a1b5ea11652fdb561edae84ab018be3e96b5a3f5caf4fe88aa8e056";
        let head = "0x51bc95f9bd3746fbd02a3cf91cf1ee87da8bcd90a1956d6d92644fa23ae38bec";
        let justified = "0x5d761347a9475f5c9ca8136773c9a948f1f5da989c031a449bb800bc44d8cfbc";
        let body: Value = serde_json::from_str(&format!(
            r#"{{
                "justified_checkpoint": {{"epoch": "140851", "root": "{justified}"}},
                "finalized_checkpoint": {{"epoch": "140850", "root": "{finalized}"}},
                "fork_choice_nodes": [
                    {{"slot": "4507168", "block_root": "{finalized}", "parent_root": "0x0000000000000000000000000000000000000000000000000000000000000000", "justified_epoch": "140848", "finalized_epoch": "140847", "weight": "39488898875000000", "validity": "OPTIMISTIC", "execution_block_hash": "0xab6837352918b02f0a62298acfc09a8f8a66f7bd0b68278447e8c1a54d891a7f", "extra_data": {{"justified_root": "{justified}", "finalized_root": "0x0f90d3820d307a1391598aae35726fa1396cf2f98ad495087584b20453124077", "best_child": "{child}", "best_descendant": "{head}"}}}},
                    {{"slot": "4507169", "block_root": "{child}", "parent_root": "{finalized}", "justified_epoch": "140848", "finalized_epoch": "140847", "weight": "39488898875000000", "validity": "OPTIMISTIC", "execution_block_hash": "0x02c40820c92ef84c92a788e6afaac5b144ae8c11d2828541e8e2197e875cee83", "extra_data": {{"justified_root": "{justified}", "finalized_root": "0x0f90d3820d307a1391598aae35726fa1396cf2f98ad495087584b20453124077", "best_child": "{head}", "best_descendant": "{head}"}}}}
                ],
                "extra_data": {{"confirmed_root": "{child}", "current_epoch_observed_justified_checkpoint": {{"epoch": "140851", "root": "{justified}"}}, "previous_epoch_greatest_unrealized_checkpoint": {{"epoch": "140851", "root": "{justified}"}}, "previous_slot_head": "{child}", "current_slot_head": "{head}"}}
            }}"#
        ))
        .unwrap();
        let f = parse_v1(body).unwrap();
        assert_eq!(
            f.extra_data,
            format!(
                r#"{{"confirmed_root":"{child}","current_epoch_observed_justified_checkpoint":{{"epoch":"140851","root":"{justified}"}},"current_slot_head":"{head}","previous_epoch_greatest_unrealized_checkpoint":{{"epoch":"140851","root":"{justified}"}},"previous_slot_head":"{child}"}}"#
            )
        );
        assert_eq!(f.finalized_checkpoint.unwrap().root, finalized);
        let [oldest, next] = f.fork_choice_nodes.as_slice() else {
            panic!("two nodes expected");
        };
        assert_eq!(oldest.parent_root, hash("00"));
        assert_eq!(oldest.validity, "optimistic");
        assert_eq!(oldest.weight.unwrap().value, 39_488_898_875_000_000);
        assert_eq!(oldest.payload_status, None);
        assert_eq!(next.parent_root, finalized);
        assert_eq!(
            next.extra_data,
            format!(
                r#"{{"best_child":"{head}","best_descendant":"{head}","finalized_root":"0x0f90d3820d307a1391598aae35726fa1396cf2f98ad495087584b20453124077","justified_root":"{justified}"}}"#
            )
        );
    }

    #[test]
    fn v1_rejects_null_fields() {
        for field in ["block_root", "execution_block_hash", "validity", "slot"] {
            let mut node = lighthouse_node("1", "aa", None, None);
            node[field] = Value::Null;
            let body = serde_json::json!({
                "justified_checkpoint": {"epoch": "0", "root": hash("02")},
                "finalized_checkpoint": {"epoch": "0", "root": hash("03")},
                "fork_choice_nodes": [node]
            });
            assert!(parse_v1(body).is_err(), "{field}");
        }
    }
}
