use std::io::Read as _;

use anyhow::{Context as _, Result, anyhow, bail};
use chrono::{DateTime, Utc};
use flate2::read::GzDecoder;
use serde::{Deserialize, Deserializer, de::Error as _};
use xatu_proto::{
    Timestamp,
    pbjson_types::UInt64Value,
    xatu::{
        ClientMeta, DebugForkChoiceReorgV2, DecoratedEvent, EpochV2, Event, SlotV2,
        client_meta::{
            AdditionalData, AdditionalEthV1DebugForkChoiceReOrgV2Data, AdditionalEthV1DebugForkChoiceV2Data,
            Ethereum, ForkChoiceSnapshotV2,
            ethereum::{Consensus, Network},
        },
        decorated_event::Data,
        eth::v1::{CheckpointV2, EventChainReorgV2, ForkChoiceNodeV2, ForkChoiceV2},
        event::Name,
    },
};

/// The `meta.client.implementation` of events built from Forky frames.
pub const IMPLEMENTATION: &str = "forky-backfill";

const SECONDS_PER_SLOT: i64 = 12;
const SLOTS_PER_EPOCH: i64 = 32;
const REORG_EVENT_SOURCE: &str = "xatu_reorg_event";
const REORG_LABEL: &str = "xatu_reorg_event_";
const EVENT_NAME_LABEL: &str = "xatu_event_name";
const TIMING_LABEL: &str = "xatu_reorg_frame_timing";
const CONSENSUS_IMPLEMENTATION_LABEL: &str = "consensus_client_implementation";
const CONSENSUS_VERSION_LABEL: &str = "consensus_client_version";
const REQUEST_DURATION_LABEL: &str = "fetch_request_duration_ms";

#[derive(Deserialize)]
struct Frame {
    data: Dump,
    metadata: Metadata,
}

#[derive(Deserialize)]
struct Metadata {
    id: String,
    node: String,
    fetched_at: DateTime<Utc>,
    #[serde(deserialize_with = "number")]
    wall_clock_slot: u64,
    #[serde(deserialize_with = "number")]
    wall_clock_epoch: u64,
    #[serde(default)]
    labels: Option<Vec<String>>,
    #[serde(default)]
    consensus_client: String,
    #[serde(default)]
    event_source: String,
}

#[derive(Deserialize)]
struct Dump {
    justified_checkpoint: Checkpoint,
    finalized_checkpoint: Checkpoint,
    fork_choice_nodes: Vec<Node>,
    #[serde(default)]
    extra_data: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Deserialize)]
struct Checkpoint {
    #[serde(deserialize_with = "number")]
    epoch: u64,
    root: String,
}

#[derive(Deserialize)]
struct Node {
    #[serde(deserialize_with = "number")]
    slot: u64,
    block_root: String,
    #[serde(default)]
    parent_root: Option<String>,
    #[serde(default, deserialize_with = "optional_number")]
    justified_epoch: Option<u64>,
    #[serde(default, deserialize_with = "optional_number")]
    finalized_epoch: Option<u64>,
    #[serde(deserialize_with = "number")]
    weight: u64,
    validity: String,
    #[serde(default)]
    execution_block_hash: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Number {
    Int(u64),
    Text(String),
}

impl Number {
    fn value<E: serde::de::Error>(self) -> Result<Option<u64>, E> {
        match self {
            Self::Int(v) => Ok(Some(v)),
            Self::Text(s) if s.is_empty() => Ok(None),
            Self::Text(s) => s.parse().map(Some).map_err(E::custom),
        }
    }
}

fn number<'de, D: Deserializer<'de>>(d: D) -> Result<u64, D::Error> {
    Number::deserialize(d)?
        .value()?
        .ok_or_else(|| D::Error::custom("empty number"))
}

fn optional_number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Option::<Number>::deserialize(d)?.map_or(Ok(None), Number::value)
}

fn uint64(value: u64) -> UInt64Value {
    UInt64Value { value }
}

fn checkpoint(c: &Checkpoint) -> CheckpointV2 {
    CheckpointV2 {
        epoch: Some(uint64(c.epoch)),
        root: c.root.to_lowercase(),
    }
}

fn node(n: Node) -> ForkChoiceNodeV2 {
    ForkChoiceNodeV2 {
        slot: Some(uint64(n.slot)),
        block_root: n.block_root.to_lowercase(),
        parent_root: n.parent_root.unwrap_or_default().to_lowercase(),
        justified_epoch: n.justified_epoch.map(uint64),
        finalized_epoch: n.finalized_epoch.map(uint64),
        weight: Some(uint64(n.weight)),
        validity: n.validity.to_lowercase(),
        execution_block_hash: n.execution_block_hash.to_lowercase(),
        ..Default::default()
    }
}

/// The network a backfill writes for, by name, with its genesis time.
#[derive(Debug, Clone)]
pub struct Chain {
    pub name: String,
    pub id: u64,
    pub genesis_time: i64,
}

impl Chain {
    pub fn by_name(name: &str) -> Result<Self> {
        let n = xatu_ethereum::networks::by_name(name).ok_or_else(|| anyhow!("unknown network {name:?}"))?;
        Ok(Self {
            name: n.name.to_string(),
            id: n.chain_id,
            genesis_time: n.genesis_time as i64,
        })
    }

    fn start(&self, slot: u64) -> Timestamp {
        Timestamp {
            seconds: self.genesis_time + slot as i64 * SECONDS_PER_SLOT,
            nanos: 0,
        }
    }
}

/// A decoded Forky frame and when it was fetched. `event` is `None` for a reorg
/// frame that is not the dump after the reorg: the dump before it, which the
/// sentry already sent as its previous dump, and reorg frames from before
/// Forky labelled which side they hold.
pub struct Converted {
    pub fetched_at: DateTime<Utc>,
    pub event: Option<DecoratedEvent>,
}

/// Decodes a gzipped Forky frame (`frames/<id>.json.gz`) into the fork choice
/// event a sentry sends for the same dump: `BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_V2`,
/// or `BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG_V2` holding the dump after the
/// reorg and the reorg event from the frame's labels. The frame's node is the
/// client name and its fetch time the snapshot timestamp.
pub fn decode(gzipped: &[u8], chain: &Chain) -> Result<Converted> {
    let mut json = Vec::new();
    GzDecoder::new(gzipped)
        .read_to_end(&mut json)
        .context("gunzipping frame")?;
    let frame: Frame = serde_json::from_slice(&json).context("decoding frame")?;
    let m = frame.metadata;
    if m.node.is_empty() {
        bail!("frame {} has no node", m.id);
    }
    let labels = m.labels.unwrap_or_default();
    let label = |name: &str| {
        let suffixes = || labels.iter().filter_map(|l| l.strip_prefix(name));
        suffixes()
            .find_map(|v| v.strip_prefix('='))
            .or_else(|| suffixes().find(|v| !v.is_empty() && !v.starts_with('_')))
            .map(str::to_string)
    };
    let timing = label(TIMING_LABEL);
    let reorg = m.event_source == REORG_EVENT_SOURCE
        || labels.iter().any(|l| l.starts_with(REORG_LABEL))
        || timing.is_some()
        || label(EVENT_NAME_LABEL).is_some_and(|n| n.contains("REORG"));
    if reorg && timing.as_deref() != Some("after") {
        return Ok(Converted {
            fetched_at: m.fetched_at,
            event: None,
        });
    }
    let reorg_number = |key: &str| label(&format!("{REORG_LABEL}{key}")).and_then(|v| v.parse::<u64>().ok());

    let slot_start = chain.start(m.wall_clock_slot);
    let fetched_ms = m.fetched_at.timestamp_millis();
    let snapshot = ForkChoiceSnapshotV2 {
        request_epoch: Some(EpochV2 {
            number: Some(uint64(m.wall_clock_epoch)),
            start_date_time: Some(chain.start(m.wall_clock_epoch * SLOTS_PER_EPOCH as u64)),
        }),
        request_slot: Some(SlotV2 {
            number: Some(uint64(m.wall_clock_slot)),
            start_date_time: Some(slot_start),
        }),
        requested_at_slot_start_diff_ms: Some(uint64(
            fetched_ms.saturating_sub(slot_start.seconds * 1000).max(0) as u64,
        )),
        request_duration_ms: label(REQUEST_DURATION_LABEL)
            .and_then(|v| v.parse().ok())
            .map(uint64),
        timestamp: Some(Timestamp::from(m.fetched_at)),
    };
    let dump = ForkChoiceV2 {
        justified_checkpoint: Some(checkpoint(&frame.data.justified_checkpoint)),
        finalized_checkpoint: Some(checkpoint(&frame.data.finalized_checkpoint)),
        fork_choice_nodes: frame.data.fork_choice_nodes.into_iter().map(node).collect(),
        extra_data: frame
            .data
            .extra_data
            .filter(|m| !m.is_empty())
            .map_or_else(String::new, |m| serde_json::Value::Object(m).to_string()),
    };

    let (name, data, additional) = if reorg {
        (
            Name::BeaconApiEthV1DebugForkChoiceReorgV2,
            Data::EthV1ForkChoiceReorgV2(DebugForkChoiceReorgV2 {
                before: None,
                after: Some(dump),
                event: Some(EventChainReorgV2 {
                    slot: reorg_number("slot").map(uint64),
                    depth: reorg_number("depth").map(uint64),
                    epoch: reorg_number("epoch").map(uint64),
                    old_head_block: label(&format!("{REORG_LABEL}old_head_block")).unwrap_or_default(),
                    new_head_block: label(&format!("{REORG_LABEL}new_head_block")).unwrap_or_default(),
                    old_head_state: label(&format!("{REORG_LABEL}old_head_state")).unwrap_or_default(),
                    new_head_state: label(&format!("{REORG_LABEL}new_head_state")).unwrap_or_default(),
                    ..Default::default()
                }),
            }),
            AdditionalData::EthV1DebugForkChoiceReorgV2(AdditionalEthV1DebugForkChoiceReOrgV2Data {
                before: None,
                after: Some(snapshot),
            }),
        )
    } else {
        (
            Name::BeaconApiEthV1DebugForkChoiceV2,
            Data::EthV1ForkChoiceV2(dump),
            AdditionalData::EthV1DebugForkChoiceV2(AdditionalEthV1DebugForkChoiceV2Data {
                snapshot: Some(snapshot),
            }),
        )
    };

    let event = DecoratedEvent {
        event: Some(Event {
            name: name as i32,
            date_time: Some(Timestamp::from(m.fetched_at)),
            id: m.id,
        }),
        meta: Some(xatu_proto::xatu::Meta {
            client: Some(ClientMeta {
                name: m.node,
                implementation: IMPLEMENTATION.to_string(),
                version: xatu_common::version::short(),
                ethereum: Some(Ethereum {
                    network: Some(Network {
                        name: chain.name.clone(),
                        id: chain.id,
                    }),
                    consensus: Some(Consensus {
                        implementation: if m.consensus_client.is_empty() {
                            label(CONSENSUS_IMPLEMENTATION_LABEL).unwrap_or_default()
                        } else {
                            m.consensus_client
                        },
                        version: label(CONSENSUS_VERSION_LABEL).unwrap_or_default(),
                    }),
                    execution: None,
                }),
                additional_data: Some(additional),
                ..ClientMeta::default()
            }),
            server: None,
        }),
        data: Some(data),
    };
    Ok(Converted {
        fetched_at: m.fetched_at,
        event: Some(event),
    })
}
