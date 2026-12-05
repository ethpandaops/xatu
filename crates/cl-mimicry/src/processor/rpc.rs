use anyhow::{Context, Result};
use xatu_ethereum::client_version::parse_execution_client_version;
use xatu_proto::xatu::{
    ConsensusEngineApiGetBlobs, ConsensusEngineApiNewPayload, DecoratedEvent, PropagationV2,
    client_meta::{
        AdditionalBeaconSyntheticBuilderPendingPaymentSettlementData,
        AdditionalBeaconSyntheticPayloadAttestationProcessedData,
        AdditionalBeaconSyntheticPayloadStatusResolvedData, AdditionalConsensusEngineApiGetBlobsData,
        AdditionalConsensusEngineApiNewPayloadData, AdditionalData as AD, AdditionalLibP2pTraceGoodbyeData,
        AdditionalLibP2pTraceHandleMetadataData, AdditionalLibP2pTraceHandleStatusData,
        AdditionalLibP2pTraceRpcDataColumnCustodyProbeData, Ethereum, ethereum::Execution,
    },
    decorated_event::Data as D,
    eth::v1::{BuilderPendingPaymentSettlement, PayloadAttestationProcessed, PayloadStatusResolved},
    event::Name,
    libp2p::TraceEventMetadata,
};

use super::{Emitted, Processor, convert, single};
use crate::{
    event::{Payload, TraceEvent},
    util::{diff_ms, positive_ms, timestamp, u32v, u64v},
};

fn now_ns() -> i128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as i128)
}

fn execution_meta(version: &str) -> Execution {
    let parsed = parse_execution_client_version(version);
    Execution {
        implementation: parsed.implementation.to_string(),
        version: parsed.version.to_string(),
        version_major: parsed.major.to_string(),
        version_minor: parsed.minor.to_string(),
        version_patch: parsed.patch.to_string(),
        ..Default::default()
    }
}

impl Processor {
    pub(super) fn handle_rpc_event(
        &self,
        event: &TraceEvent,
        tm: &TraceEventMetadata,
    ) -> Result<Vec<Emitted>> {
        let e = &self.events;
        let tm = Some(tm.clone());
        match event.kind.as_str() {
            "HANDLE_METADATA" => {
                let name = Name::Libp2pTraceHandleMetadata;
                if !self.gate(e.handle_metadata_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let data = convert::handle_metadata(event)
                    .context("failed to convert event to handle metadata event")?;
                let meta = self.meta_with(AD::Libp2pTraceHandleMetadata(
                    AdditionalLibP2pTraceHandleMetadataData { metadata: tm },
                ));
                single(self.decorated(name, event, meta, D::Libp2pTraceHandleMetadata(data)))
            }
            "HANDLE_STATUS" => {
                let name = Name::Libp2pTraceHandleStatus;
                if !self.gate(e.handle_status_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let data = convert::handle_status(event)
                    .context("failed to convert event to handle status event")?;
                let meta = self.meta_with(AD::Libp2pTraceHandleStatus(
                    AdditionalLibP2pTraceHandleStatusData { metadata: tm },
                ));
                single(self.decorated(name, event, meta, D::Libp2pTraceHandleStatus(data)))
            }
            "REQUEST_GOODBYE" => {
                let name = Name::Libp2pTraceGoodbye;
                if !self.gate(e.goodbye_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let data = convert::goodbye(event).context("failed to convert event to goodbye event")?;
                let meta = self.meta_with(AD::Libp2pTraceGoodbye(AdditionalLibP2pTraceGoodbyeData {
                    metadata: tm,
                }));
                single(self.decorated(name, event, meta, D::Libp2pTraceGoodbye(data)))
            }
            "CUSTODY_PROBE" => {
                let name = Name::Libp2pTraceRpcDataColumnCustodyProbe;
                if !self.gate(e.custody_probe_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let data = convert::custody_probe(event)
                    .context("failed to convert event to custody probe event")?;
                let epoch = self.wallclock.epoch(u64::from(data.epoch.map_or(0, |v| v.value)));
                let slot = self.wallclock.slot(u64::from(data.slot.map_or(0, |v| v.value)));
                let response_ms = data.response_time_ms.map_or(0, |v| v.value);
                let request_time =
                    self.adjusted(event.timestamp_ns + i128::from(response_ms.wrapping_mul(-1_000_000)));
                let extra = AdditionalLibP2pTraceRpcDataColumnCustodyProbeData {
                    metadata: tm,
                    epoch: Some(epoch.epoch_v2()),
                    slot: Some(slot.slot_v2()),
                    wallclock_slot: Some(self.wallclock.slot_at(request_time).slot_v2()),
                    wallclock_epoch: Some(self.wallclock.epoch_at(request_time).epoch_v2()),
                };
                let meta = self.meta_with(AD::Libp2pTraceRpcDataColumnCustodyProbe(extra));
                single(self.decorated(name, event, meta, D::Libp2pTraceRpcDataColumnCustodyProbe(data)))
            }
            "CONSENSUS_ENGINE_API_NEWPAYLOAD" => {
                let name = Name::ConsensusEngineApiNewPayload;
                if !self.gate(e.engine_api_new_payload_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::EngineNewPayload(p) = &event.payload else {
                    return Err(anyhow::anyhow!(
                        "invalid payload type for ConsensusEngineAPINewPayload: expected *TraceEventConsensusEngineAPINewPayload"
                    ))
                    .context("failed to convert event to consensus engine API new payload event");
                };
                let data = ConsensusEngineApiNewPayload {
                    requested_at: Some(timestamp(p.requested_at)),
                    duration_ms: u64v((p.duration / 1_000_000) as u64),
                    slot: u64v(p.slot),
                    block_root: p.block_root.clone(),
                    parent_block_root: p.parent_block_root.clone(),
                    proposer_index: u64v(p.proposer_index),
                    block_number: u64v(p.block_number),
                    block_hash: p.block_hash.clone(),
                    parent_hash: p.parent_hash.clone(),
                    gas_used: u64v(p.gas_used),
                    gas_limit: u64v(p.gas_limit),
                    tx_count: u32v(p.tx_count),
                    blob_count: u32v(p.blob_count),
                    status: p.status.clone(),
                    latest_valid_hash: p.latest_valid_hash.clone(),
                    validation_error: p.validation_error.clone(),
                    method_version: p.method_version.clone(),
                };
                let slot = self.wallclock.slot(p.slot);
                let epoch = self.wallclock.epoch_of_slot(p.slot);
                let mut meta = self.meta_with(AD::ConsensusEngineApiNewPayload(
                    AdditionalConsensusEngineApiNewPayloadData {
                        slot: Some(slot.slot_v2()),
                        epoch: Some(epoch.epoch_v2()),
                    },
                ));
                meta.ethereum.get_or_insert_with(Ethereum::default).execution =
                    Some(execution_meta(&p.execution_client_version));
                let at = self.adjusted(now_ns());
                single(DecoratedEvent::new(
                    name,
                    timestamp(at),
                    meta,
                    D::ConsensusEngineApiNewPayload(data),
                ))
            }
            "CONSENSUS_ENGINE_API_GETBLOBS" => {
                let name = Name::ConsensusEngineApiGetBlobs;
                if !self.gate(e.engine_api_get_blobs_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::EngineGetBlobs(p) = &event.payload else {
                    return Err(anyhow::anyhow!(
                        "invalid payload type for ConsensusEngineAPIGetBlobs: expected *TraceEventConsensusEngineAPIGetBlobs"
                    ))
                    .context("failed to convert event to consensus engine API get blobs event");
                };
                let data = ConsensusEngineApiGetBlobs {
                    requested_at: Some(timestamp(p.requested_at)),
                    duration_ms: u64v((p.duration / 1_000_000) as u64),
                    slot: u64v(p.slot),
                    block_root: p.block_root.clone(),
                    parent_block_root: p.parent_block_root.clone(),
                    requested_count: u32v(p.requested_count),
                    versioned_hashes: p.versioned_hashes.clone().unwrap_or_default(),
                    returned_count: u32v(p.returned_count),
                    status: p.status.clone(),
                    error_message: p.error_message.clone(),
                    method_version: p.method_version.clone(),
                };
                let slot = self.wallclock.slot(p.slot);
                let epoch = self.wallclock.epoch_of_slot(p.slot);
                let mut meta = self.meta_with(AD::ConsensusEngineApiGetBlobs(
                    AdditionalConsensusEngineApiGetBlobsData {
                        slot: Some(slot.slot_v2()),
                        epoch: Some(epoch.epoch_v2()),
                    },
                ));
                meta.ethereum.get_or_insert_with(Ethereum::default).execution =
                    Some(execution_meta(&p.execution_client_version));
                let at = self.adjusted(now_ns());
                single(DecoratedEvent::new(
                    name,
                    timestamp(at),
                    meta,
                    D::ConsensusEngineApiGetBlobs(data),
                ))
            }
            "BEACON_SYNTHETIC_PAYLOAD_STATUS_RESOLVED" => {
                let name = Name::BeaconSyntheticPayloadStatusResolved;
                if !self.gate(e.beacon_synthetic_payload_status_resolved_enabled, event, name) {
                    return Ok(Vec::new());
                }
                let Payload::PayloadStatusResolved(p) = &event.payload else {
                    return Err(anyhow::anyhow!(
                        "invalid payload type for BeaconSyntheticPayloadStatusResolved"
                    ))
                    .context("failed to convert event to beacon synthetic payload status resolved event");
                };
                let data = PayloadStatusResolved {
                    slot: u64v(p.slot),
                    block_root: p.block_root.clone(),
                    block_hash: p.block_hash.clone(),
                    status: p.status as i32,
                    previous_status: p.previous_status as i32,
                    payload_timeliness_votes_positive: u64v(p.payload_timeliness_votes_positive),
                    payload_timeliness_votes_negative: p.payload_timeliness_votes_negative.and_then(u64v),
                    payload_timeliness_votes_absent: p.payload_timeliness_votes_absent.and_then(u64v),
                    data_available_votes_positive: u64v(p.data_available_votes_positive),
                    data_available_votes_negative: p.data_available_votes_negative.and_then(u64v),
                    data_available_votes_absent: p.data_available_votes_absent.and_then(u64v),
                    ptc_size: u64v(p.ptc_size),
                    resolved_at: Some(timestamp(p.resolved_at)),
                };
                let slot = self.wallclock.slot(p.slot);
                let epoch = self.wallclock.epoch_of_slot(p.slot);
                let extra = AdditionalBeaconSyntheticPayloadStatusResolvedData {
                    slot: Some(slot.slot_v2()),
                    epoch: Some(epoch.epoch_v2()),
                    propagation: Some(PropagationV2 {
                        slot_start_diff: u64v(positive_ms(diff_ms(p.resolved_at, slot.start_ns))),
                    }),
                };
                let meta = self.meta_with(AD::BeaconSyntheticPayloadStatusResolved(extra));
                single(self.decorated(name, event, meta, D::BeaconSyntheticPayloadStatusResolved(data)))
            }
            "BEACON_SYNTHETIC_BUILDER_PENDING_PAYMENT_SETTLEMENT" => {
                let name = Name::BeaconSyntheticBuilderPendingPaymentSettlement;
                if !self.gate(
                    e.beacon_synthetic_builder_pending_payment_settlement_enabled,
                    event,
                    name,
                ) {
                    return Ok(Vec::new());
                }
                let Payload::BuilderPendingPaymentSettlement(p) = &event.payload else {
                    return Err(anyhow::anyhow!(
                        "invalid payload type for BeaconSyntheticBuilderPendingPaymentSettlement"
                    ))
                    .context("failed to convert event to beacon synthetic builder pending payment settlement event");
                };
                let data = BuilderPendingPaymentSettlement {
                    epoch: u64v(p.epoch),
                    builder_index: u64v(p.builder_index),
                    fee_recipient: p.fee_recipient.clone(),
                    amount: u64v(p.amount),
                    weight: u64v(p.weight),
                    quorum: u64v(p.quorum),
                    outcome: p.outcome as i32,
                    resolved_at: Some(timestamp(p.resolved_at)),
                };
                let extra = AdditionalBeaconSyntheticBuilderPendingPaymentSettlementData {
                    epoch: Some(self.wallclock.epoch(p.epoch).epoch_v2()),
                };
                let meta = self.meta_with(AD::BeaconSyntheticBuilderPendingPaymentSettlement(extra));
                single(self.decorated(
                    name,
                    event,
                    meta,
                    D::BeaconSyntheticBuilderPendingPaymentSettlement(data),
                ))
            }
            "BEACON_SYNTHETIC_PAYLOAD_ATTESTATION_PROCESSED" => {
                let name = Name::BeaconSyntheticPayloadAttestationProcessed;
                if !self.gate(
                    e.beacon_synthetic_payload_attestation_processed_enabled,
                    event,
                    name,
                ) {
                    return Ok(Vec::new());
                }
                let Payload::PayloadAttestationProcessed(p) = &event.payload else {
                    return Err(anyhow::anyhow!(
                        "invalid payload type for BeaconSyntheticPayloadAttestationProcessed"
                    ))
                    .context(
                        "failed to convert event to beacon synthetic payload attestation processed event",
                    );
                };
                let data = PayloadAttestationProcessed {
                    slot: u64v(p.slot),
                    beacon_block_root: p.beacon_block_root.clone(),
                    validator_index: u64v(p.validator_index),
                    payload_present: p.payload_present,
                    blob_data_available: p.blob_data_available,
                    peer_id: p.peer_id.clone(),
                    processing_duration_ms: u64v(p.processing_duration_ms),
                    received_at: Some(timestamp(p.received_at)),
                    processed_at: Some(timestamp(p.processed_at)),
                };
                let slot = self.wallclock.slot(p.slot);
                let epoch = self.wallclock.epoch_of_slot(p.slot);
                let extra = AdditionalBeaconSyntheticPayloadAttestationProcessedData {
                    slot: Some(slot.slot_v2()),
                    epoch: Some(epoch.epoch_v2()),
                    propagation: Some(PropagationV2 {
                        slot_start_diff: u64v(positive_ms(diff_ms(p.processed_at, slot.start_ns))),
                    }),
                };
                let meta = self.meta_with(AD::BeaconSyntheticPayloadAttestationProcessed(extra));
                single(self.decorated(
                    name,
                    event,
                    meta,
                    D::BeaconSyntheticPayloadAttestationProcessed(data),
                ))
            }
            _ => Ok(Vec::new()),
        }
    }
}
