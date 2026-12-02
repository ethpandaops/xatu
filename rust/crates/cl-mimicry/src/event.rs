use std::collections::HashMap;

use anyhow::{Context, Result, anyhow, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, de::DeserializeOwned};
use serde_json::value::RawValue;
use ssz::Decode;

use crate::ssz as wire;

/// A Hermes `host.TraceEvent` as handed to the cl-mimicry processor.
#[derive(Debug)]
pub struct TraceEvent {
    pub kind: String,
    pub topic: String,
    pub peer_id: String,
    pub timestamp_ns: i128,
    pub payload: Payload,
}

/// The concrete Go payload types Hermes attaches to trace events.
#[derive(Debug)]
pub enum Payload {
    None,
    Map(GoMap),
    RpcMeta(RpcMeta),
    Connection(Connection),
    Heartbeat(Heartbeat),
    Identify(Identify),
    Gossip(GossipMeta, Gossip),
    MessagePayload(MessagePayload),
    PartialDataColumn(PartialDataColumn),
    PartialDataColumnOutcome(PartialDataColumnOutcome),
    DataColumnCompleted(DataColumnCompleted),
    CustodyProbe(CustodyProbe),
    EngineNewPayload(EngineNewPayload),
    EngineGetBlobs(EngineGetBlobs),
    PayloadStatusResolved(PayloadStatusResolved),
    BuilderPendingPaymentSettlement(BuilderPendingPaymentSettlement),
    PayloadAttestationProcessed(PayloadAttestationProcessed),
    Other(String, Option<GossipMeta>),
}

#[derive(Debug)]
pub enum Gossip {
    Phase0Block(Box<wire::SignedBeaconBlockPhase0>),
    AltairBlock(Box<wire::SignedBeaconBlockAltair>),
    BellatrixBlock(Box<wire::SignedBeaconBlockBellatrix>),
    CapellaBlock(Box<wire::SignedBeaconBlockCapella>),
    DenebBlock(Box<wire::SignedBeaconBlockDeneb>),
    ElectraBlock(Box<wire::SignedBeaconBlockElectra>),
    FuluBlock(Box<wire::SignedBeaconBlockFulu>),
    GloasBlock(Box<wire::SignedBeaconBlockGloas>),
    Attestation(Box<wire::AttestationBase>),
    AttestationElectra(Box<wire::AttestationElectra>),
    SingleAttestation(Box<wire::SingleAttestation>),
    AggregateBase(Box<wire::SignedAggregateAndProofBase>),
    AggregateElectra(Box<wire::SignedAggregateAndProofElectra>),
    AggregateGloas(Box<wire::SignedAggregateAndProofElectra>),
    BlobSidecar(Box<wire::BlobSidecar>),
    DataColumnSidecar(Box<wire::DataColumnSidecarFulu>),
    DataColumnSidecarGloas(Box<wire::DataColumnSidecarGloas>),
    ExecutionPayloadEnvelope(Box<wire::SignedExecutionPayloadEnvelope>),
    ExecutionPayloadBid(Box<wire::SignedExecutionPayloadBid>),
    PayloadAttestationMessage(Box<wire::PayloadAttestationMessage>),
    ProposerPreferences(Box<wire::SignedProposerPreferences>),
}

/// `TraceEventPayloadMetaData`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GossipMeta {
    #[serde(rename = "PeerID")]
    pub peer_id: String,
    #[serde(rename = "Topic")]
    pub topic: String,
    #[serde(rename = "MsgID")]
    pub msg_id: String,
    #[serde(rename = "MsgSize")]
    pub msg_size: i64,
}

/// A value of a `map[string]any` payload, tagged with its Go dynamic type so that the
/// processor's type assertions behave as they do on Hermes' values.
#[derive(Debug, Clone)]
pub enum GoValue {
    String(String),
    PeerId(String),
    ProtocolId(String),
    Int(i64),
    Int64(i64),
    Uint64(u64),
    Uint32(u32),
    Float64(f64),
    Bool(bool),
    Nil,
    Slot(u64),
    Epoch(u64),
    Time(i128),
    Map(GoMap),
    Other(String),
}

pub type GoMap = HashMap<String, GoValue>;

impl<'de> Deserialize<'de> for GoValue {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let (kind, value): (String, serde_json::Value) = Deserialize::deserialize(d)?;
        go_value(&kind, value).map_err(serde::de::Error::custom)
    }
}

fn go_value(kind: &str, value: serde_json::Value) -> Result<GoValue> {
    let as_u64 = |v: &serde_json::Value| {
        v.as_u64()
            .ok_or_else(|| anyhow!("expected unsigned integer for {kind}"))
    };
    let as_i64 = |v: &serde_json::Value| v.as_i64().ok_or_else(|| anyhow!("expected integer for {kind}"));
    let as_str = |v: serde_json::Value| match v {
        serde_json::Value::String(s) => Ok(s),
        _ => Err(anyhow!("expected string for {kind}")),
    };
    Ok(match kind {
        "string" => GoValue::String(as_str(value)?),
        "peer.ID" => GoValue::PeerId(as_str(value)?),
        "protocol.ID" => GoValue::ProtocolId(as_str(value)?),
        "int" => GoValue::Int(as_i64(&value)?),
        "int64" => GoValue::Int64(as_i64(&value)?),
        "uint64" => GoValue::Uint64(as_u64(&value)?),
        "uint32" => GoValue::Uint32(u32::try_from(as_u64(&value)?)?),
        "float64" => GoValue::Float64(
            value
                .as_f64()
                .ok_or_else(|| anyhow!("expected number for float64"))?,
        ),
        "bool" => GoValue::Bool(value.as_bool().ok_or_else(|| anyhow!("expected bool"))?),
        "nil" => GoValue::Nil,
        "primitives.Slot" => GoValue::Slot(as_u64(&value)?),
        "primitives.Epoch" => GoValue::Epoch(as_u64(&value)?),
        "time.Time" => GoValue::Time(parse_time(&as_str(value)?)?),
        "map" => GoValue::Map(serde_json::from_value(value)?),
        other => GoValue::Other(other.to_string()),
    })
}

pub fn parse_time(s: &str) -> Result<i128> {
    let dt = chrono::DateTime::parse_from_rfc3339(s).with_context(|| format!("invalid timestamp {s:?}"))?;
    Ok(i128::from(dt.timestamp()) * 1_000_000_000 + i128::from(dt.timestamp_subsec_nanos()))
}

fn go_time<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<i128, D::Error> {
    let s: String = Deserialize::deserialize(d)?;
    parse_time(&s).map_err(serde::de::Error::custom)
}

fn base64_bytes<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<u8>, D::Error> {
    let s: Option<String> = Deserialize::deserialize(d)?;
    match s {
        None => Ok(Vec::new()),
        Some(s) => STANDARD.decode(s).map_err(serde::de::Error::custom),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RpcMeta {
    #[serde(rename = "PeerID")]
    pub peer_id: String,
    #[serde(rename = "Subs")]
    pub subscriptions: Option<Vec<RpcMetaSub>>,
    #[serde(rename = "Msgs")]
    pub messages: Option<Vec<RpcMetaMsg>>,
    #[serde(rename = "Control")]
    pub control: Option<RpcMetaControl>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct RpcMetaSub {
    pub subscribe: bool,
    #[serde(rename = "TopicID")]
    pub topic_id: String,
    pub requests_partial: Option<bool>,
    pub supports_sending_partial: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RpcMetaMsg {
    #[serde(rename = "MsgID")]
    pub msg_id: String,
    #[serde(rename = "Topic")]
    pub topic: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RpcMetaControl {
    #[serde(rename = "IHave")]
    pub ihave: Option<Vec<RpcControlIHave>>,
    #[serde(rename = "IWant")]
    pub iwant: Option<Vec<RpcControlMsgIds>>,
    #[serde(rename = "Graft")]
    pub graft: Option<Vec<RpcControlTopic>>,
    #[serde(rename = "Prune")]
    pub prune: Option<Vec<RpcControlPrune>>,
    #[serde(rename = "Idontwant")]
    pub idontwant: Option<Vec<RpcControlMsgIds>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RpcControlIHave {
    #[serde(rename = "TopicID")]
    pub topic_id: String,
    #[serde(rename = "MsgIDs")]
    pub msg_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RpcControlMsgIds {
    #[serde(rename = "MsgIDs")]
    pub msg_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RpcControlTopic {
    #[serde(rename = "TopicID")]
    pub topic_id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RpcControlPrune {
    #[serde(rename = "TopicID")]
    pub topic_id: String,
    #[serde(rename = "PeerIDs")]
    pub peer_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Connection {
    pub remote_peer: String,
    pub remote_maddrs: String,
    pub agent_version: String,
    pub direction: String,
    #[serde(deserialize_with = "go_time")]
    pub opened: i128,
    pub limited: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Heartbeat {
    pub remote_peer: String,
    pub remote_maddrs: String,
    pub latency_ms: i64,
    pub agent_version: String,
    pub direction: u32,
    #[serde(default)]
    pub protocols: Option<Vec<String>>,
    pub connection_age_ns: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Identify {
    pub remote_peer: String,
    pub success: bool,
    pub error: String,
    pub agent_version: String,
    pub protocol_version: String,
    #[serde(default)]
    pub protocols: Option<Vec<String>>,
    #[serde(default)]
    pub listen_addrs: Option<Vec<String>>,
    pub observed_addr: String,
    pub transport: String,
    pub security: String,
    pub muxer: String,
    pub direction: String,
    pub remote_multiaddr: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct MessagePayload {
    #[serde(flatten)]
    pub meta: GossipMeta,
    #[serde(default, deserialize_with = "base64_bytes")]
    pub data: Vec<u8>,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub reject_reason: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PartialDataColumn {
    #[serde(flatten)]
    pub meta: GossipMeta,
    pub direction: String,
    pub capture_point: String,
    #[serde(rename = "GroupID")]
    pub group_id: String,
    pub group_version: u32,
    pub block_root: String,
    pub slot: u64,
    pub column_index: u64,
    pub has_message: bool,
    pub cells_count: u32,
    pub cells_bitmap: String,
    pub bitmap_length: u32,
    pub has_header: bool,
    #[serde(rename = "KZGCommitmentsCount")]
    pub kzg_commitments_count: u32,
    pub proposer_index: u64,
    pub has_metadata: bool,
    pub metadata_size: u32,
    pub metadata_available_count: u32,
    pub metadata_requests_count: u32,
    pub metadata_available: String,
    pub metadata_requests: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct PartialDataColumnOutcome {
    #[serde(flatten)]
    pub meta: GossipMeta,
    #[serde(rename = "GroupID")]
    pub group_id: String,
    pub block_root: String,
    pub slot: u64,
    pub column_index: u64,
    pub stage: String,
    pub outcome: String,
    pub reason: String,
    pub cells_count: u32,
    pub new_cells_count: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct DataColumnCompleted {
    #[serde(flatten)]
    pub meta: GossipMeta,
    pub block_root: String,
    pub slot: u64,
    pub column_index: u64,
    pub completed_via: String,
    pub cells_total: u32,
    pub cells_from_gossip: u32,
    #[serde(rename = "CellsFromEL")]
    pub cells_from_el: u32,
    pub contributing_peers: u32,
    #[serde(rename = "KZGCommitmentsCount")]
    pub kzg_commitments_count: u32,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct CustodyProbe {
    #[serde(flatten)]
    pub meta: GossipMeta,
    pub peer_id: Option<String>,
    pub epoch: u64,
    pub slot: u64,
    pub block_hash: String,
    pub column_id: u64,
    pub result: String,
    pub duration: i64,
    pub column_size: i64,
    pub error: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EngineNewPayload {
    #[serde(flatten)]
    pub meta: GossipMeta,
    #[serde(deserialize_with = "go_time")]
    pub requested_at: i128,
    pub duration: i64,
    pub slot: u64,
    pub block_root: String,
    pub parent_block_root: String,
    pub proposer_index: u64,
    pub block_number: u64,
    pub block_hash: String,
    pub parent_hash: String,
    pub gas_used: u64,
    pub gas_limit: u64,
    pub tx_count: u32,
    pub blob_count: u32,
    pub status: String,
    pub latest_valid_hash: String,
    pub validation_error: String,
    pub method_version: String,
    pub execution_client_version: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EngineGetBlobs {
    #[serde(flatten)]
    pub meta: GossipMeta,
    #[serde(deserialize_with = "go_time")]
    pub requested_at: i128,
    pub duration: i64,
    pub slot: u64,
    pub block_root: String,
    pub parent_block_root: String,
    pub requested_count: u32,
    #[serde(default)]
    pub versioned_hashes: Option<Vec<String>>,
    pub returned_count: u32,
    pub status: String,
    pub error_message: String,
    pub method_version: String,
    pub execution_client_version: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PayloadStatusResolved {
    #[serde(flatten)]
    pub meta: GossipMeta,
    #[serde(deserialize_with = "go_time")]
    pub resolved_at: i128,
    pub slot: u64,
    pub block_root: String,
    pub block_hash: String,
    pub status: u32,
    pub previous_status: u32,
    pub payload_timeliness_votes_positive: u64,
    #[serde(default)]
    pub payload_timeliness_votes_negative: Option<u64>,
    #[serde(default)]
    pub payload_timeliness_votes_absent: Option<u64>,
    pub data_available_votes_positive: u64,
    #[serde(default)]
    pub data_available_votes_negative: Option<u64>,
    #[serde(default)]
    pub data_available_votes_absent: Option<u64>,
    pub ptc_size: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PayloadAttestationProcessed {
    #[serde(flatten)]
    pub meta: GossipMeta,
    #[serde(deserialize_with = "go_time")]
    pub received_at: i128,
    #[serde(deserialize_with = "go_time")]
    pub processed_at: i128,
    pub slot: u64,
    pub beacon_block_root: String,
    pub validator_index: u64,
    pub payload_present: bool,
    pub blob_data_available: bool,
    pub peer_id: String,
    pub processing_duration_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BuilderPendingPaymentSettlement {
    #[serde(flatten)]
    pub meta: GossipMeta,
    #[serde(deserialize_with = "go_time")]
    pub resolved_at: i128,
    pub epoch: u64,
    pub builder_index: u64,
    pub fee_recipient: String,
    pub amount: u64,
    pub weight: u64,
    pub quorum: u64,
    pub outcome: u32,
}

#[derive(Deserialize)]
struct RawEvent<'a> {
    #[serde(rename = "Type")]
    kind: String,
    #[serde(rename = "Topic", default)]
    topic: String,
    #[serde(rename = "PeerID", default)]
    peer_id: String,
    #[serde(rename = "Timestamp")]
    timestamp: &'a str,
    #[serde(rename = "PayloadType", default)]
    payload_type: String,
    #[serde(rename = "Data", borrow, default)]
    data: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct SszPayload {
    #[serde(rename = "PeerID", default)]
    peer_id: String,
    #[serde(rename = "Topic", default)]
    topic: String,
    #[serde(rename = "MsgID", default)]
    msg_id: String,
    #[serde(rename = "MsgSize", default)]
    msg_size: i64,
    #[serde(rename = "SSZ", deserialize_with = "base64_bytes")]
    ssz: Vec<u8>,
}

fn json<T: DeserializeOwned>(data: Option<&RawValue>) -> Result<T> {
    let raw = data.ok_or_else(|| anyhow!("missing Data"))?;
    Ok(serde_json::from_str(raw.get())?)
}

fn ssz_decode<T: Decode>(bytes: &[u8]) -> Result<Box<T>> {
    T::from_ssz_bytes(bytes)
        .map(Box::new)
        .map_err(|e| anyhow!("ssz decode: {e:?}"))
}

impl TraceEvent {
    /// Parses one NDJSON input line into the payload type Hermes would have produced.
    pub fn from_json_line(line: &str) -> Result<Self> {
        let raw: RawEvent<'_> = serde_json::from_str(line)?;
        let payload = decode_payload(&raw.payload_type, raw.data)
            .with_context(|| format!("decoding {} payload of {}", raw.payload_type, raw.kind))?;
        Ok(Self {
            kind: raw.kind,
            topic: raw.topic,
            peer_id: raw.peer_id,
            timestamp_ns: parse_time(raw.timestamp)?,
            payload,
        })
    }
}

fn decode_payload(payload_type: &str, data: Option<&RawValue>) -> Result<Payload> {
    if data.is_none_or(|d| d.get() == "null") && !payload_type.is_empty() && payload_type != "map" {
        bail!("missing Data");
    }
    let gossip = |f: fn(&[u8]) -> Result<Gossip>| -> Result<Payload> {
        let p: SszPayload = json(data)?;
        let gossip = f(&p.ssz)?;
        let meta = GossipMeta {
            peer_id: p.peer_id,
            topic: p.topic,
            msg_id: p.msg_id,
            msg_size: p.msg_size,
        };
        Ok(Payload::Gossip(meta, gossip))
    };
    Ok(match payload_type {
        "" => Payload::None,
        "map" => match data {
            Some(d) if d.get() != "null" => Payload::Map(serde_json::from_str(d.get())?),
            _ => Payload::Map(GoMap::new()),
        },
        "RpcMeta" => Payload::RpcMeta(json(data)?),
        "Connection" => Payload::Connection(json(data)?),
        "Heartbeat" => Payload::Heartbeat(json(data)?),
        "Identify" => Payload::Identify(json(data)?),
        "Phase0Block" => gossip(|b| Ok(Gossip::Phase0Block(ssz_decode(b)?)))?,
        "AltairBlock" => gossip(|b| Ok(Gossip::AltairBlock(ssz_decode(b)?)))?,
        "BellatrixBlock" => gossip(|b| Ok(Gossip::BellatrixBlock(ssz_decode(b)?)))?,
        "CapellaBlock" => gossip(|b| Ok(Gossip::CapellaBlock(ssz_decode(b)?)))?,
        "DenebBlock" => gossip(|b| Ok(Gossip::DenebBlock(ssz_decode(b)?)))?,
        "ElectraBlock" => gossip(|b| Ok(Gossip::ElectraBlock(ssz_decode(b)?)))?,
        "FuluBlock" => gossip(|b| Ok(Gossip::FuluBlock(ssz_decode(b)?)))?,
        "GloasBlock" => gossip(|b| Ok(Gossip::GloasBlock(ssz_decode(b)?)))?,
        "Attestation" => gossip(|b| Ok(Gossip::Attestation(ssz_decode(b)?)))?,
        "AttestationElectra" => gossip(|b| Ok(Gossip::AttestationElectra(ssz_decode(b)?)))?,
        "SingleAttestation" => gossip(|b| Ok(Gossip::SingleAttestation(ssz_decode(b)?)))?,
        "SignedAggregateAttestationAndProof" => gossip(|b| Ok(Gossip::AggregateBase(ssz_decode(b)?)))?,
        "SignedAggregateAttestationAndProofElectra" => {
            gossip(|b| Ok(Gossip::AggregateElectra(ssz_decode(b)?)))?
        }
        "SignedAggregateAttestationAndProofGloas" => gossip(|b| Ok(Gossip::AggregateGloas(ssz_decode(b)?)))?,
        "BlobSidecar" => gossip(|b| Ok(Gossip::BlobSidecar(ssz_decode(b)?)))?,
        "DataColumnSidecar" => gossip(|b| Ok(Gossip::DataColumnSidecar(ssz_decode(b)?)))?,
        "DataColumnSidecarGloas" => gossip(|b| Ok(Gossip::DataColumnSidecarGloas(ssz_decode(b)?)))?,
        "ExecutionPayloadEnvelope" => gossip(|b| Ok(Gossip::ExecutionPayloadEnvelope(ssz_decode(b)?)))?,
        "ExecutionPayloadBid" => gossip(|b| Ok(Gossip::ExecutionPayloadBid(ssz_decode(b)?)))?,
        "PayloadAttestationMessage" => gossip(|b| Ok(Gossip::PayloadAttestationMessage(ssz_decode(b)?)))?,
        "ProposerPreferences" => gossip(|b| Ok(Gossip::ProposerPreferences(ssz_decode(b)?)))?,
        "MessagePayload" => Payload::MessagePayload(json(data)?),
        "PartialDataColumn" => Payload::PartialDataColumn(json(data)?),
        "PartialDataColumnOutcome" => Payload::PartialDataColumnOutcome(json(data)?),
        "DataColumnCompleted" => Payload::DataColumnCompleted(json(data)?),
        "CustodyProbe" => Payload::CustodyProbe(json(data)?),
        "EngineAPINewPayload" => Payload::EngineNewPayload(json(data)?),
        "EngineAPIGetBlobs" => Payload::EngineGetBlobs(json(data)?),
        "BeaconSyntheticPayloadStatusResolved" => Payload::PayloadStatusResolved(json(data)?),
        "BeaconSyntheticBuilderPendingPaymentSettlement" => {
            Payload::BuilderPendingPaymentSettlement(json(data)?)
        }
        "BeaconSyntheticPayloadAttestationProcessed" => Payload::PayloadAttestationProcessed(json(data)?),
        other => Payload::Other(other.to_string(), json::<GossipMeta>(data).ok()),
    })
}

impl TraceEvent {
    /// `GetMsgID`: the `MsgID` of a map payload or of a pointer-to-struct payload.
    pub fn msg_id(&self) -> &str {
        match &self.payload {
            Payload::Map(m) => match m.get("MsgID") {
                Some(GoValue::String(s)) => s,
                _ => "",
            },
            Payload::Gossip(meta, _) | Payload::Other(_, Some(meta)) => &meta.msg_id,
            Payload::MessagePayload(p) => &p.meta.msg_id,
            Payload::PartialDataColumn(p) => &p.meta.msg_id,
            Payload::PartialDataColumnOutcome(p) => &p.meta.msg_id,
            Payload::DataColumnCompleted(p) => &p.meta.msg_id,
            Payload::CustodyProbe(p) => &p.meta.msg_id,
            Payload::EngineNewPayload(p) => &p.meta.msg_id,
            Payload::EngineGetBlobs(p) => &p.meta.msg_id,
            Payload::PayloadStatusResolved(p) => &p.meta.msg_id,
            Payload::BuilderPendingPaymentSettlement(p) => &p.meta.msg_id,
            Payload::PayloadAttestationProcessed(p) => &p.meta.msg_id,
            _ => "",
        }
    }

    /// The topic `ShouldTraceMessage` shards on: the first of `GetGossipTopics`.
    ///
    /// Go collects the topics into a map and takes whichever it iterates first, so an event
    /// with several distinct topics is sharded on an arbitrary one; this returns the first
    /// topic in event order instead.
    pub fn first_topic(&self) -> String {
        if !self.topic.is_empty() {
            return self.topic.clone();
        }
        match &self.payload {
            Payload::Map(m) => match m.get("Topic") {
                Some(GoValue::String(s)) => s.clone(),
                _ => String::new(),
            },
            Payload::RpcMeta(meta) => rpc_meta_first_topic(meta),
            _ => String::new(),
        }
    }
}

fn rpc_meta_first_topic(meta: &RpcMeta) -> String {
    let msgs = meta.messages.iter().flatten().map(|m| m.topic.as_str());
    let subs = meta.subscriptions.iter().flatten().map(|s| s.topic_id.as_str());
    let (ihave, graft, prune): (Vec<&str>, Vec<&str>, Vec<&str>) = match &meta.control {
        Some(c) => (
            c.ihave.iter().flatten().map(|i| i.topic_id.as_str()).collect(),
            c.graft.iter().flatten().map(|g| g.topic_id.as_str()).collect(),
            c.prune.iter().flatten().map(|p| p.topic_id.as_str()).collect(),
        ),
        None => (Vec::new(), Vec::new(), Vec::new()),
    };
    msgs.chain(subs)
        .chain(ihave)
        .chain(graft)
        .chain(prune)
        .find(|t| !t.is_empty())
        .unwrap_or_default()
        .to_string()
}
