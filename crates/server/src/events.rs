use std::time::Duration;

use pbjson_types::{BoolValue, StringValue, UInt32Value};
use xatu_proto::xatu::{
    DecoratedEvent, Event, ServerMeta,
    client_meta::AdditionalData as ClientData,
    decorated_event::Data,
    eth::v2::{event_block, event_block_v2},
    event,
    server_meta::{
        AdditionalBeaconP2pAttestationData, AdditionalData as ServerData,
        AdditionalLibP2pTraceSyntheticHeartbeatData, AdditionalLibp2PTraceConnectedData,
        AdditionalLibp2PTraceDisconnectedData, AdditionalLibp2PTraceIdentifyData,
        AdditionalNodeRecordConsensusData, AdditionalNodeRecordExecutionData, Peer,
    },
};

use crate::{
    geoip::{self, Provider},
    store::Cache,
};

/// Why an event was rejected; either aborts the whole request.
#[derive(Debug)]
pub enum RouteError {
    Unknown(String),
    Invalid(String, std::borrow::Cow<'static, str>),
}

impl std::fmt::Display for RouteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(n) => write!(
                f,
                "failed to create event for {n} event handler: event type {n} is unknown "
            ),
            Self::Invalid(n, why) => write!(f, "{n} event failed validation: {why}"),
        }
    }
}

/// The event's proto enum name, or its number when the name is unknown.
pub fn event_name(ev: &Event) -> std::borrow::Cow<'static, str> {
    event::Name::try_from(ev.name).map_or_else(|_| ev.name.to_string().into(), |n| n.as_str_name().into())
}

macro_rules! routes {
    ($($name:literal => $variant:ident,)*) => {
        #[allow(deprecated, reason = "deprecated event payloads are still ingested")]
        fn data_matches(name: &str, data: Option<&Data>) -> Option<bool> {
            Some(match name {
                $($name => matches!(data, Some(Data::$variant(_))),)*
                _ => return None,
            })
        }
    };
}

routes! {
    "BEACON_API_ETH_V1_BEACON_ATTESTATION_REWARD" => EthV1BeaconAttestationReward,
    "BEACON_API_ETH_V1_BEACON_BLOB" => EthV1BeaconBlob,
    "BEACON_API_ETH_V1_BEACON_BLOB_SIDECAR" => EthV1BeaconBlockBlobSidecar,
    "BEACON_API_ETH_V1_BEACON_BLOCK_REWARD" => EthV1BeaconBlockReward,
    "BEACON_API_ETH_V1_BEACON_COMMITTEE" => EthV1BeaconCommittee,
    "BEACON_API_ETH_V1_BEACON_PHASE0_ATTESTATION_REWARD" => EthV1BeaconPhase0AttestationReward,
    "BEACON_API_ETH_V1_BEACON_PHASE0_BLOCK_REWARD" => EthV1BeaconPhase0BlockReward,
    "BEACON_API_ETH_V1_BEACON_STATE_BUILDER" => EthV1BeaconStateBuilder,
    "BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_PAYMENT" => EthV1BeaconStateBuilderPendingPayment,
    "BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_WITHDRAWAL" => EthV1BeaconStateBuilderPendingWithdrawal,
    "BEACON_API_ETH_V1_BEACON_STATE_EXECUTION_PAYLOAD_AVAILABILITY" => EthV1BeaconStateExecutionPayloadAvailability,
    "BEACON_API_ETH_V1_BEACON_STATE_FINALITY_CHECKPOINT" => EthV1BeaconStateFinalityCheckpoint,
    "BEACON_API_ETH_V1_BEACON_STATE_PENDING_CONSOLIDATION" => EthV1BeaconStatePendingConsolidation,
    "BEACON_API_ETH_V1_BEACON_STATE_PENDING_DEPOSIT" => EthV1BeaconStatePendingDeposit,
    "BEACON_API_ETH_V1_BEACON_STATE_PENDING_PARTIAL_WITHDRAWAL" => EthV1BeaconStatePendingPartialWithdrawal,
    "BEACON_API_ETH_V1_BEACON_STATE_PTC_MEMBER" => EthV1BeaconStatePtcMember,
    "BEACON_API_ETH_V1_BEACON_STATE_RANDAO" => EthV1BeaconStateRandao,
    "BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE" => EthV1BeaconSyncCommittee,
    "BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE_REWARD" => EthV1BeaconSyncCommitteeReward,
    "BEACON_API_ETH_V1_BEACON_VALIDATORS" => EthV1Validators,
    "BEACON_API_ETH_V1_DEBUG_FORK_CHOICE" => EthV1ForkChoice,
    "BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG" => EthV1ForkChoiceReorg,
    "BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_REORG_V2" => EthV1ForkChoiceReorgV2,
    "BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_V2" => EthV1ForkChoiceV2,
    "BEACON_API_ETH_V1_EVENTS_ATTESTATION" => EthV1EventsAttestation,
    "BEACON_API_ETH_V1_EVENTS_ATTESTATION_V2" => EthV1EventsAttestationV2,
    "BEACON_API_ETH_V1_EVENTS_BLOB_SIDECAR" => EthV1EventsBlobSidecar,
    "BEACON_API_ETH_V1_EVENTS_BLOCK" => EthV1EventsBlock,
    "BEACON_API_ETH_V1_EVENTS_BLOCK_GOSSIP" => EthV1EventsBlockGossip,
    "BEACON_API_ETH_V1_EVENTS_BLOCK_V2" => EthV1EventsBlockV2,
    "BEACON_API_ETH_V1_EVENTS_CHAIN_REORG" => EthV1EventsChainReorg,
    "BEACON_API_ETH_V1_EVENTS_CHAIN_REORG_V2" => EthV1EventsChainReorgV2,
    "BEACON_API_ETH_V1_EVENTS_CONTRIBUTION_AND_PROOF" => EthV1EventsContributionAndProof,
    "BEACON_API_ETH_V1_EVENTS_CONTRIBUTION_AND_PROOF_V2" => EthV1EventsContributionAndProofV2,
    "BEACON_API_ETH_V1_EVENTS_DATA_COLUMN_SIDECAR" => EthV1EventsDataColumnSidecar,
    "BEACON_API_ETH_V1_EVENTS_EXECUTION_PAYLOAD" => EthV1EventsExecutionPayload,
    "BEACON_API_ETH_V1_EVENTS_EXECUTION_PAYLOAD_AVAILABLE" => EthV1EventsExecutionPayloadAvailable,
    "BEACON_API_ETH_V1_EVENTS_EXECUTION_PAYLOAD_BID" => EthV1EventsExecutionPayloadBid,
    "BEACON_API_ETH_V1_EVENTS_EXECUTION_PAYLOAD_GOSSIP" => EthV1EventsExecutionPayloadGossip,
    "BEACON_API_ETH_V1_EVENTS_FAST_CONFIRMATION" => EthV1EventsFastConfirmation,
    "BEACON_API_ETH_V1_EVENTS_FINALIZED_CHECKPOINT" => EthV1EventsFinalizedCheckpoint,
    "BEACON_API_ETH_V1_EVENTS_FINALIZED_CHECKPOINT_V2" => EthV1EventsFinalizedCheckpointV2,
    "BEACON_API_ETH_V1_EVENTS_HEAD" => EthV1EventsHead,
    "BEACON_API_ETH_V1_EVENTS_HEAD_V2" => EthV1EventsHeadV2,
    "BEACON_API_ETH_V1_EVENTS_HEAD_V3" => EthV1EventsHeadV3,
    "BEACON_API_ETH_V1_EVENTS_PAYLOAD_ATTESTATION" => EthV1EventsPayloadAttestation,
    "BEACON_API_ETH_V1_EVENTS_PROPOSER_PREFERENCES" => EthV1EventsProposerPreferences,
    "BEACON_API_ETH_V1_EVENTS_VOLUNTARY_EXIT" => EthV1EventsVoluntaryExit,
    "BEACON_API_ETH_V1_EVENTS_VOLUNTARY_EXIT_V2" => EthV1EventsVoluntaryExitV2,
    "BEACON_API_ETH_V1_PROPOSER_DUTY" => EthV1ProposerDuty,
    "BEACON_API_ETH_V1_VALIDATOR_ATTESTATION_DATA" => EthV1ValidatorAttestationData,
    "BEACON_API_ETH_V2_BEACON_BLOCK" => EthV2BeaconBlock,
    "BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST" => EthV2BeaconBlockAccessList,
    "BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST_SUMMARY" => EthV2BeaconBlockAccessListSummary,
    "BEACON_API_ETH_V2_BEACON_BLOCK_ATTESTER_SLASHING" => EthV2BeaconBlockAttesterSlashing,
    "BEACON_API_ETH_V2_BEACON_BLOCK_BLS_TO_EXECUTION_CHANGE" => EthV2BeaconBlockBlsToExecutionChange,
    "BEACON_API_ETH_V2_BEACON_BLOCK_DEPOSIT" => EthV2BeaconBlockDeposit,
    "BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION" => EthV2BeaconBlockElaboratedAttestation,
    "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_PAYLOAD_BID" => EthV2BeaconBlockExecutionPayloadBid,
    "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_DEPOSIT" => EthV2BeaconBlockExecutionRequestBuilderDeposit,
    "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_EXIT" => EthV2BeaconBlockExecutionRequestBuilderExit,
    "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_CONSOLIDATION" => EthV2BeaconBlockExecutionRequestConsolidation,
    "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_DEPOSIT" => EthV2BeaconBlockExecutionRequestDeposit,
    "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_WITHDRAWAL" => EthV2BeaconBlockExecutionRequestWithdrawal,
    "BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_TRANSACTION" => EthV2BeaconBlockExecutionTransaction,
    "BEACON_API_ETH_V2_BEACON_BLOCK_GRAFFITI" => EthV2BeaconBlockGraffiti,
    "BEACON_API_ETH_V2_BEACON_BLOCK_PAYLOAD_ATTESTATION" => EthV2BeaconBlockPayloadAttestation,
    "BEACON_API_ETH_V2_BEACON_BLOCK_PROPOSER_SLASHING" => EthV2BeaconBlockProposerSlashing,
    "BEACON_API_ETH_V2_BEACON_BLOCK_SYNC_AGGREGATE" => EthV2BeaconBlockSyncAggregate,
    "BEACON_API_ETH_V2_BEACON_BLOCK_V2" => EthV2BeaconBlockV2,
    "BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT" => EthV2BeaconBlockVoluntaryExit,
    "BEACON_API_ETH_V2_BEACON_BLOCK_WITHDRAWAL" => EthV2BeaconBlockWithdrawal,
    "BEACON_API_ETH_V3_VALIDATOR_BLOCK" => EthV3ValidatorBlock,
    "BEACON_P2P_ATTESTATION" => BeaconP2pAttestation,
    "BEACON_SYNTHETIC_BUILDER_PENDING_PAYMENT_SETTLEMENT" => BeaconSyntheticBuilderPendingPaymentSettlement,
    "BEACON_SYNTHETIC_PAYLOAD_ATTESTATION_PROCESSED" => BeaconSyntheticPayloadAttestationProcessed,
    "BEACON_SYNTHETIC_PAYLOAD_STATUS_RESOLVED" => BeaconSyntheticPayloadStatusResolved,
    "CONSENSUS_ENGINE_API_GET_BLOBS" => ConsensusEngineApiGetBlobs,
    "CONSENSUS_ENGINE_API_NEW_PAYLOAD" => ConsensusEngineApiNewPayload,
    "EXECUTION_BLOCK_METRICS" => ExecutionBlockMetrics,
    "EXECUTION_ENGINE_GET_BLOBS" => ExecutionEngineGetBlobs,
    "EXECUTION_ENGINE_NEW_PAYLOAD" => ExecutionEngineNewPayload,
    "EXECUTION_MPT_DEPTH" => ExecutionMptDepth,
    "EXECUTION_STATE_SIZE" => ExecutionStateSize,
    "EXECUTION_STATE_SIZE_DELTA" => ExecutionStateSizeDelta,
    "LIBP2P_TRACE_ADD_PEER" => Libp2pTraceAddPeer,
    "LIBP2P_TRACE_CONNECTED" => Libp2pTraceConnected,
    "LIBP2P_TRACE_DATA_COLUMN_COMPLETED" => Libp2pTraceDataColumnCompleted,
    "LIBP2P_TRACE_DELIVER_MESSAGE" => Libp2pTraceDeliverMessage,
    "LIBP2P_TRACE_DISCONNECTED" => Libp2pTraceDisconnected,
    "LIBP2P_TRACE_DROP_RPC" => Libp2pTraceDropRpc,
    "LIBP2P_TRACE_DUPLICATE_MESSAGE" => Libp2pTraceDuplicateMessage,
    "LIBP2P_TRACE_GOODBYE" => Libp2pTraceGoodbye,
    "LIBP2P_TRACE_GOSSIPSUB_AGGREGATE_AND_PROOF" => Libp2pTraceGossipsubAggregateAndProof,
    "LIBP2P_TRACE_GOSSIPSUB_BEACON_ATTESTATION" => Libp2pTraceGossipsubBeaconAttestation,
    "LIBP2P_TRACE_GOSSIPSUB_BEACON_BLOCK" => Libp2pTraceGossipsubBeaconBlock,
    "LIBP2P_TRACE_GOSSIPSUB_BLOB_SIDECAR" => Libp2pTraceGossipsubBlobSidecar,
    "LIBP2P_TRACE_GOSSIPSUB_DATA_COLUMN_SIDECAR" => Libp2pTraceGossipsubDataColumnSidecar,
    "LIBP2P_TRACE_GOSSIPSUB_EXECUTION_PAYLOAD_BID" => Libp2pTraceGossipsubExecutionPayloadBid,
    "LIBP2P_TRACE_GOSSIPSUB_EXECUTION_PAYLOAD_ENVELOPE" => Libp2pTraceGossipsubExecutionPayloadEnvelope,
    "LIBP2P_TRACE_GOSSIPSUB_MESSAGE_PAYLOAD" => Libp2pTraceGossipsubMessagePayload,
    "LIBP2P_TRACE_GOSSIPSUB_PARTIAL_DATA_COLUMN" => Libp2pTraceGossipsubPartialDataColumn,
    "LIBP2P_TRACE_GOSSIPSUB_PARTIAL_DATA_COLUMN_OUTCOME" => Libp2pTraceGossipsubPartialDataColumnOutcome,
    "LIBP2P_TRACE_GOSSIPSUB_PAYLOAD_ATTESTATION_MESSAGE" => Libp2pTraceGossipsubPayloadAttestationMessage,
    "LIBP2P_TRACE_GOSSIPSUB_PROPOSER_PREFERENCES" => Libp2pTraceGossipsubProposerPreferences,
    "LIBP2P_TRACE_GRAFT" => Libp2pTraceGraft,
    "LIBP2P_TRACE_HANDLE_METADATA" => Libp2pTraceHandleMetadata,
    "LIBP2P_TRACE_HANDLE_STATUS" => Libp2pTraceHandleStatus,
    "LIBP2P_TRACE_IDENTIFY" => Libp2pTraceIdentify,
    "LIBP2P_TRACE_JOIN" => Libp2pTraceJoin,
    "LIBP2P_TRACE_LEAVE" => Libp2pTraceLeave,
    "LIBP2P_TRACE_PRUNE" => Libp2pTracePrune,
    "LIBP2P_TRACE_PUBLISH_MESSAGE" => Libp2pTracePublishMessage,
    "LIBP2P_TRACE_RECV_RPC" => Libp2pTraceRecvRpc,
    "LIBP2P_TRACE_REJECT_MESSAGE" => Libp2pTraceRejectMessage,
    "LIBP2P_TRACE_REMOVE_PEER" => Libp2pTraceRemovePeer,
    "LIBP2P_TRACE_RPC_META_CONTROL_GRAFT" => Libp2pTraceRpcMetaControlGraft,
    "LIBP2P_TRACE_RPC_META_CONTROL_IDONTWANT" => Libp2pTraceRpcMetaControlIdontwant,
    "LIBP2P_TRACE_RPC_META_CONTROL_IHAVE" => Libp2pTraceRpcMetaControlIhave,
    "LIBP2P_TRACE_RPC_META_CONTROL_IWANT" => Libp2pTraceRpcMetaControlIwant,
    "LIBP2P_TRACE_RPC_META_CONTROL_PRUNE" => Libp2pTraceRpcMetaControlPrune,
    "LIBP2P_TRACE_RPC_META_MESSAGE" => Libp2pTraceRpcMetaMessage,
    "LIBP2P_TRACE_RPC_META_SUBSCRIPTION" => Libp2pTraceRpcMetaSubscription,
    "LIBP2P_TRACE_SEND_RPC" => Libp2pTraceSendRpc,
    "LIBP2P_TRACE_SYNTHETIC_HEARTBEAT" => Libp2pTraceSyntheticHeartbeat,
    "MEMPOOL_BLOB_TRANSACTION_ANNOUNCEMENT" => MempoolBlobTransactionAnnouncement,
    "MEMPOOL_TRANSACTION" => MempoolTransaction,
    "MEMPOOL_TRANSACTION_REMOVED" => MempoolTransactionRemoved,
    "MEMPOOL_TRANSACTION_V2" => MempoolTransactionV2,
    "MEV_RELAY_BID_TRACE_BUILDER_BLOCK_SUBMISSION" => MevRelayBidTraceBuilderBlockSubmission,
    "MEV_RELAY_PROPOSER_PAYLOAD_DELIVERED" => MevRelayPayloadDelivered,
    "MEV_RELAY_VALIDATOR_REGISTRATION" => MevRelayValidatorRegistration,
    "NODE_RECORD_CONSENSUS" => NodeRecordConsensus,
    "NODE_RECORD_EXECUTION" => NodeRecordExecution,
    "LIBP2P_TRACE_RPC_DATA_COLUMN_CUSTODY_PROBE" => Libp2pTraceRpcDataColumnCustodyProbe,
}

macro_rules! telemetry {
    (
        envelope: { $($ename:literal => $evariant:ident,)* }
        metric: { $($mname:literal => $mvariant:ident,)* }
    ) => {
        /// Validates a client telemetry event a sentry received over OTLP, or
        /// returns `None` for other event types.
        fn validate_telemetry(name: &str, data: Option<&Data>) -> Option<Result<(), String>> {
            let failure = match (name, data) {
                $(($ename, Some(Data::$evariant(d))) => d
                    .envelope
                    .as_ref()
                    .is_none_or(|e| e.process_id.is_empty() || e.event_seq.is_none())
                    .then(|| format!("{name} telemetry envelope is missing process_id or event_seq")),)*
                $(($mname, Some(Data::$mvariant(d))) => d
                    .metric
                    .as_ref()
                    .is_none_or(|m| m.process_id.is_empty() || m.time_unix_ns.is_none())
                    .then(|| format!("{name} metric is missing process_id or time")),)*
                ($($ename)|* | $($mname)|*, _) => Some(format!("event data is not {name}")),
                _ => return None,
            };
            Some(failure.map_or(Ok(()), Err))
        }
    };
}

telemetry! {
    envelope: {
        "OTEL_PQ_CONTEXT" => OtelPqContext,
        "OTEL_PQ_AGGREGATE_RECEIVED" => OtelPqAggregateReceived,
        "OTEL_PQ_AGGREGATE_RECEIVE_INCOMPLETE" => OtelPqAggregateReceiveIncomplete,
        "OTEL_PQ_WAP_SERVICE" => OtelPqWapService,
        "OTEL_ORBIT_CONTEXT" => OtelOrbitContext,
        "OTEL_ORBIT_DUTY_SCHEDULED" => OtelOrbitDutyScheduled,
        "OTEL_ORBIT_DUTY_COMPLETED" => OtelOrbitDutyCompleted,
        "OTEL_ORBIT_PROPOSAL_ATTEMPT" => OtelOrbitProposalAttempt,
        "OTEL_ORBIT_BLOCK_VERIFICATION" => OtelOrbitBlockVerification,
        "OTEL_PQ_AGGREGATE_PROCESSED" => OtelPqAggregateProcessed,
        "OTEL_PQ_AGGREGATE_PUBLISHED" => OtelPqAggregatePublished,
        "OTEL_PQ_VALIDATION_BATCH" => OtelPqValidationBatch,
        "OTEL_PQ_OPERATION_ADMITTED" => OtelPqOperationAdmitted,
        "OTEL_PQ_OPERATION_COMPLETED" => OtelPqOperationCompleted,
        "OTEL_PQ_DUTY_SCHEDULED" => OtelPqDutyScheduled,
        "OTEL_PQ_DUTY_COMPLETED" => OtelPqDutyCompleted,
        "OTEL_PQ_AGGREGATE_TRAFFIC" => OtelPqAggregateTraffic,
        "OTEL_CL_CONTEXT" => OtelClContext,
        "OTEL_CL_OBJECT_PUBLISHED" => OtelClObjectPublished,
        "OTEL_CL_OBJECT_RECEIVED" => OtelClObjectReceived,
        "OTEL_CL_OBJECT_PROCESSED" => OtelClObjectProcessed,
        "OTEL_CL_OBJECT_STAGE" => OtelClObjectStage,
        "OTEL_CL_TRAFFIC_CONTEXT" => OtelClTrafficContext,
        "OTEL_CL_TRAFFIC_OBJECT_BYTES" => OtelClTrafficObjectBytes,
        "OTEL_CL_ATTESTATION_SUBSCRIPTION" => OtelClAttestationSubscription,
        "OTEL_PQ_AGGREGATE_PUBLICATION" => OtelPqAggregatePublication,
        "OTEL_CL_OBJECT_PUBLICATION" => OtelClObjectPublication,
    }
    metric: {
        "OTEL_METRICS_SUM" => OtelMetricsSum,
        "OTEL_METRICS_GAUGE" => OtelMetricsGauge,
        "OTEL_METRICS_HISTOGRAM" => OtelMetricsHistogram,
    }
}

fn sv(v: Option<&StringValue>) -> &str {
    v.map_or("", |s| s.value.as_str())
}

trait StateRoot {
    fn root(&self) -> &str;
}

impl StateRoot for String {
    fn root(&self) -> &str {
        self
    }
}

impl StateRoot for Option<StringValue> {
    fn root(&self) -> &str {
        sv(self.as_ref())
    }
}

#[allow(deprecated, reason = "deprecated event payloads are still ingested")]
pub fn validate(name: &str, ev: &DecoratedEvent) -> Result<(), RouteError> {
    let data = ev.data.as_ref();
    if let Some(result) = validate_telemetry(name, data) {
        return result.map_err(|why| RouteError::Invalid(name.to_string(), why.into()));
    }
    match data_matches(name, data) {
        None => return Err(RouteError::Unknown(name.to_string())),
        Some(false) => {
            return Err(RouteError::Invalid(
                name.to_string(),
                "failed to cast event data".into(),
            ));
        }
        Some(true) => {}
    }
    let invalid = |why: &'static str| Err(RouteError::Invalid(name.to_string(), why.into()));
    match data {
        Some(Data::EthV1BeaconStateRandao(d)) if d.randao.is_empty() => invalid("randao is empty"),
        Some(Data::EthV1ForkChoiceReorg(d)) if d.before.is_none() && d.after.is_none() => {
            invalid("both before and after fork choice snapshots are nil")
        }
        Some(Data::EthV1ForkChoiceReorgV2(d)) if d.before.is_none() && d.after.is_none() => {
            invalid("both before and after fork choice snapshots are nil")
        }
        Some(Data::EthV1Validators(d)) if d.validators.is_empty() => invalid("no validators found"),
        Some(Data::Libp2pTraceRpcDataColumnCustodyProbe(d)) if sv(d.peer_id.as_ref()).is_empty() => {
            invalid("peer_id is required")
        }
        Some(Data::Libp2pTraceSyntheticHeartbeat(d)) if d.remote_peer.is_none() => {
            invalid("remote peer is nil")
        }
        Some(Data::Libp2pTraceIdentify(d)) if d.remote_peer.is_none() => invalid("remote peer is nil"),
        Some(Data::MevRelayValidatorRegistration(d))
            if d.message
                .as_ref()
                .and_then(|m| m.pubkey.as_ref())
                .is_some_and(|p| p.value.is_empty()) =>
        {
            invalid("validator pubkey is empty")
        }
        _ => Ok(()),
    }
}

fn client_data(ev: &DecoratedEvent) -> Option<&ClientData> {
    ev.meta.as_ref()?.client.as_ref()?.additional_data.as_ref()
}

fn v1_state_root<'a>(version: &str, msg: Option<&'a event_block::Message>) -> Option<&'a str> {
    use event_block::Message as M;
    Some(match (version, msg?) {
        ("phase0", M::Phase0Block(b)) => b.state_root.root(),
        ("altair", M::AltairBlock(b)) => b.state_root.root(),
        ("bellatrix", M::BellatrixBlock(b)) => b.state_root.root(),
        ("capella", M::CapellaBlock(b)) => b.state_root.root(),
        ("deneb", M::DenebBlock(b)) => b.state_root.root(),
        ("electra", M::ElectraBlock(b)) => b.state_root.root(),
        ("fulu", M::FuluBlock(b)) => b.state_root.root(),
        ("gloas", M::GloasBlock(b)) => b.state_root.root(),
        _ => return None,
    })
}

fn v2_state_root<'a>(version: &str, msg: Option<&'a event_block_v2::Message>, pq: bool) -> Option<&'a str> {
    use event_block_v2::Message as M;
    Some(match (version, msg?) {
        ("phase0", M::Phase0Block(b)) => b.state_root.root(),
        ("altair", M::AltairBlock(b)) => b.state_root.root(),
        ("bellatrix", M::BellatrixBlock(b)) => b.state_root.root(),
        ("capella", M::CapellaBlock(b)) => b.state_root.root(),
        ("deneb", M::DenebBlock(b)) => b.state_root.root(),
        ("electra", M::ElectraBlock(b)) => b.state_root.root(),
        ("fulu", M::FuluBlock(b)) => b.state_root.root(),
        ("gloas", M::GloasBlock(b)) => b.state_root.root(),
        ("pq", M::PqBlock(b)) if pq => b.state_root.root(),
        _ => return None,
    })
}

const BLOCK_TTL: Duration = Duration::from_mins(30);

async fn seen_before(cache: &Cache, hash: &str, version: &str) -> bool {
    match cache
        .get_or_set(&format!("beacon_block:{hash}"), version, BLOCK_TTL)
        .await
    {
        Ok((_, retrieved)) => retrieved,
        Err(e) => {
            tracing::error!(error = %e, "failed to retrieve from cache");
            true
        }
    }
}

/// Returns true when the event must be dropped (duplicate or malformed blocks).
#[allow(deprecated, reason = "deprecated event payloads are still ingested")]
pub async fn filter(ev: &DecoratedEvent, cache: &Cache) -> bool {
    match (ev.data.as_ref(), client_data(ev)) {
        (Some(Data::EthV2BeaconBlock(d)), Some(ClientData::EthV2BeaconBlock(a))) => {
            let version = a.version.as_str();
            match v1_state_root(version, d.message.as_ref()) {
                Some(hash) if !hash.is_empty() => seen_before(cache, hash, version).await,
                _ => true,
            }
        }
        (Some(Data::EthV2BeaconBlockV2(d)), Some(ClientData::EthV2BeaconBlockV2(a))) => {
            let version = a.version.as_str();
            match v2_state_root(version, d.message.as_ref(), true) {
                Some(hash) if !hash.is_empty() => {
                    !a.finalized_when_requested && seen_before(cache, hash, version).await
                }
                _ => true,
            }
        }
        (Some(Data::EthV3ValidatorBlock(d)), Some(ClientData::EthV3ValidatorBlock(a))) => {
            v2_state_root(&a.version, d.message.as_ref(), false).is_none_or(str::is_empty)
        }
        (Some(Data::EthV2BeaconBlock(_) | Data::EthV2BeaconBlockV2(_) | Data::EthV3ValidatorBlock(_)), _) => {
            true
        }
        _ => false,
    }
}

fn multiaddr_ip(maddr: &str) -> Option<&str> {
    if maddr.is_empty() {
        return None;
    }
    let parts: Vec<&str> = maddr.split('/').collect();
    parts.get(2).copied().filter(|s| !s.is_empty())
}

fn peer_geo(geo: Option<&Provider>, ip: Option<&str>) -> Option<Peer> {
    let ip = ip?;
    geoip::parse_ip(ip)?;
    Some(Peer {
        geo: Some(geo?.lookup_geo(ip)?),
    })
}

fn node_record_geo(geo: Option<&Provider>, ip: &str) -> Option<xatu_proto::xatu::server_meta::Geo> {
    let parsed = geoip::parse_ip(ip)?;
    let r = geo?.lookup_ip(parsed, geoip::Precision::Full);
    match r {
        Ok(r) => Some(r.to_geo(true)),
        Err(e) => {
            tracing::warn!(ip = %ip, error = %e, "failed to lookup geoip data");
            None
        }
    }
}

struct Endpoint {
    ip: Option<String>,
    tcp: Option<u32>,
    udp: Option<u32>,
    quic: Option<u32>,
    has_ipv6: bool,
}

fn enr_endpoint(enr: &str) -> Option<(crate::enr::ParsedEnr, Endpoint)> {
    if enr.is_empty() {
        return None;
    }
    let p = match crate::enr::parse(enr) {
        Ok(p) => p,
        Err(e) => {
            tracing::error!(error = %e, enr = %enr, "failed to parse ENR");
            return None;
        }
    };
    let ep = if p.ip4.is_some() {
        Endpoint {
            ip: p.ip4.clone(),
            tcp: p.tcp4,
            udp: p.udp4,
            quic: p.quic4,
            has_ipv6: p.ip6.is_some(),
        }
    } else if p.ip6.is_some() {
        Endpoint {
            ip: p.ip6.clone(),
            tcp: p.tcp6,
            udp: p.udp6,
            quic: p.quic6,
            has_ipv6: true,
        }
    } else {
        Endpoint {
            ip: None,
            tcp: None,
            udp: None,
            quic: None,
            has_ipv6: false,
        }
    };
    Some((p, ep))
}

fn wrap_u32(v: Option<u32>) -> Option<UInt32Value> {
    v.map(|value| UInt32Value { value })
}

/// Adds server-side enrichment (peer geo, ENR endpoints) to the server meta and event data.
pub fn append_server_meta(ev: &mut DecoratedEvent, meta: &mut ServerMeta, geo: Option<&Provider>) {
    let additional = match ev.data.as_mut() {
        Some(Data::BeaconP2pAttestation(_)) => {
            let ip = if let Some(ClientData::BeaconP2pAttestation(a)) = client_data(ev) {
                a.peer.as_ref().map(|p| p.ip.clone())
            } else {
                tracing::error!("failed to cast client additional data");
                None
            };
            peer_geo(geo, ip.as_deref().filter(|s| !s.is_empty())).map(|peer| {
                ServerData::BeaconP2pAttestation(AdditionalBeaconP2pAttestationData { peer: Some(peer) })
            })
        }
        Some(Data::Libp2pTraceConnected(d)) => {
            peer_geo(geo, multiaddr_ip(sv(d.remote_maddrs.as_ref()))).map(|peer| {
                ServerData::Libp2pTraceConnected(AdditionalLibp2PTraceConnectedData { peer: Some(peer) })
            })
        }
        Some(Data::Libp2pTraceDisconnected(d)) => peer_geo(geo, multiaddr_ip(sv(d.remote_maddrs.as_ref())))
            .map(|peer| {
                ServerData::Libp2pTraceDisconnected(AdditionalLibp2PTraceDisconnectedData {
                    peer: Some(peer),
                })
            }),
        Some(Data::Libp2pTraceSyntheticHeartbeat(d)) => {
            peer_geo(geo, multiaddr_ip(sv(d.remote_maddrs.as_ref()))).map(|peer| {
                ServerData::Libp2pTraceSyntheticHeartbeat(AdditionalLibP2pTraceSyntheticHeartbeatData {
                    peer: Some(peer),
                })
            })
        }
        Some(Data::Libp2pTraceIdentify(d)) => peer_geo(geo, multiaddr_ip(sv(d.remote_multiaddr.as_ref())))
            .map(|peer| {
                ServerData::Libp2pTraceIdentify(AdditionalLibp2PTraceIdentifyData { peer: Some(peer) })
            }),
        Some(Data::NodeRecordConsensus(d)) => {
            let Some((_, ep)) = enr_endpoint(sv(d.enr.as_ref())) else {
                return;
            };
            if let Some(ip) = ep.ip {
                d.ip = Some(StringValue { value: ip });
                if ep.tcp.is_some() {
                    d.tcp = wrap_u32(ep.tcp);
                }
                if ep.udp.is_some() {
                    d.udp = wrap_u32(ep.udp);
                }
                if ep.quic.is_some() {
                    d.quic = wrap_u32(ep.quic);
                }
            }
            let Some(ip) = d.ip.as_ref().map(|v| v.value.clone()) else {
                return;
            };
            if ep.has_ipv6 {
                d.has_ipv6 = Some(BoolValue { value: true });
            }
            node_record_geo(geo, &ip)
                .map(|g| ServerData::NodeRecordConsensus(AdditionalNodeRecordConsensusData { geo: Some(g) }))
        }
        Some(Data::NodeRecordExecution(d)) => {
            let Some((parsed, ep)) = enr_endpoint(sv(d.enr.as_ref())) else {
                return;
            };
            d.node_id = Some(StringValue {
                value: parsed.node_id,
            });
            if let Some(ip) = ep.ip {
                d.ip = Some(StringValue { value: ip });
                if ep.tcp.is_some() {
                    d.tcp = wrap_u32(ep.tcp);
                }
                if ep.udp.is_some() {
                    d.udp = wrap_u32(ep.udp);
                }
            }
            let Some(ip) = d.ip.as_ref().map(|v| v.value.clone()) else {
                return;
            };
            if ep.has_ipv6 {
                d.has_ipv6 = Some(BoolValue { value: true });
            }
            node_record_geo(geo, &ip)
                .map(|g| ServerData::NodeRecordExecution(AdditionalNodeRecordExecutionData { geo: Some(g) }))
        }
        _ => None,
    };
    if additional.is_some() {
        meta.additional_data = additional;
    }
}

#[cfg(test)]
mod tests {
    use xatu_proto::xatu::{Event, decorated_event::Data, eth::v1::EventHeadV2};

    use super::*;

    #[test]
    fn known_names_validate_their_payload_type() {
        let ev = DecoratedEvent {
            event: Some(Event::default()),
            data: Some(Data::EthV1EventsHeadV2(EventHeadV2::default())),
            ..Default::default()
        };
        assert!(validate("BEACON_API_ETH_V1_EVENTS_HEAD_V2", &ev).is_ok());
        assert!(matches!(
            validate("BEACON_API_ETH_V1_EVENTS_BLOCK_V2", &ev),
            Err(RouteError::Invalid(..))
        ));
        assert!(matches!(
            validate("BEACON_API_ETH_V1_EVENTS_UNKNOWN", &ev),
            Err(RouteError::Unknown(_))
        ));
    }

    #[test]
    fn telemetry_events_need_their_payload_and_identity() {
        use pbjson_types::UInt64Value;
        use xatu_proto::xatu::telemetry::{Envelope, cl, metrics, pq};

        let event = |data| DecoratedEvent {
            event: Some(Event::default()),
            data: Some(data),
            ..Default::default()
        };
        let envelope = Envelope {
            process_id: "11111111-1111-4111-8111-111111111111".into(),
            event_seq: Some(UInt64Value { value: 0 }),
            ..Default::default()
        };
        let scheduled = event(Data::OtelPqDutyScheduled(pq::DutyScheduled {
            envelope: Some(envelope.clone()),
            ..Default::default()
        }));
        assert!(validate("OTEL_PQ_DUTY_SCHEDULED", &scheduled).is_ok());
        assert_eq!(
            validate("OTEL_PQ_DUTY_COMPLETED", &scheduled).map_err(|e| e.to_string()),
            Err(
                "OTEL_PQ_DUTY_COMPLETED event failed validation: event data is not OTEL_PQ_DUTY_COMPLETED"
                    .into()
            )
        );
        let anonymous = event(Data::OtelPqContext(pq::Context {
            envelope: Some(Envelope::default()),
            ..Default::default()
        }));
        assert_eq!(
            validate("OTEL_PQ_CONTEXT", &anonymous).map_err(|e| e.to_string()),
            Err("OTEL_PQ_CONTEXT event failed validation: OTEL_PQ_CONTEXT telemetry envelope is missing process_id or event_seq".into())
        );
        assert!(validate("OTEL_PQ_CONTEXT", &DecoratedEvent::default()).is_err());

        let wap_service = event(Data::OtelPqWapService(pq::WapService {
            envelope: Some(envelope.clone()),
            ..Default::default()
        }));
        assert!(validate("OTEL_PQ_WAP_SERVICE", &wap_service).is_ok());
        assert!(validate("OTEL_PQ_AGGREGATE_RECEIVE_INCOMPLETE", &wap_service).is_err());

        let object_bytes = event(Data::OtelClTrafficObjectBytes(cl::TrafficObjectBytes {
            envelope: Some(envelope.clone()),
            ..Default::default()
        }));
        assert!(validate("OTEL_CL_TRAFFIC_OBJECT_BYTES", &object_bytes).is_ok());
        assert!(validate("OTEL_CL_TRAFFIC_CONTEXT", &object_bytes).is_err());

        let subscription = event(Data::OtelClAttestationSubscription(cl::AttestationSubscription {
            envelope: Some(envelope.clone()),
            ..Default::default()
        }));
        assert!(validate("OTEL_CL_ATTESTATION_SUBSCRIPTION", &subscription).is_ok());
        assert!(validate("OTEL_CL_CONTEXT", &subscription).is_err());

        let metric = metrics::Metric {
            process_id: envelope.process_id,
            time_unix_ns: Some(UInt64Value { value: 1 }),
            ..Default::default()
        };
        let sum = event(Data::OtelMetricsSum(metrics::Sum {
            metric: Some(metric.clone()),
            ..Default::default()
        }));
        assert!(validate("OTEL_METRICS_SUM", &sum).is_ok());
        assert!(validate("OTEL_METRICS_GAUGE", &sum).is_err());
        let untimed = event(Data::OtelMetricsGauge(metrics::Gauge {
            metric: Some(metrics::Metric {
                time_unix_ns: None,
                ..metric
            }),
            ..Default::default()
        }));
        assert_eq!(
            validate("OTEL_METRICS_GAUGE", &untimed).map_err(|e| e.to_string()),
            Err("OTEL_METRICS_GAUGE event failed validation: OTEL_METRICS_GAUGE metric is missing process_id or time".into())
        );
    }

    #[tokio::test]
    async fn telemetry_events_are_never_filtered() {
        let cache = Cache::new(&crate::store::Config::default()).unwrap();
        let ev = DecoratedEvent {
            data: Some(Data::OtelPqContext(
                xatu_proto::xatu::telemetry::pq::Context::default(),
            )),
            ..Default::default()
        };
        assert!(!filter(&ev, &cache).await);
    }

    #[tokio::test]
    async fn pq_blocks_are_deduplicated_by_state_root() {
        use xatu_proto::xatu::{
            ClientMeta, Meta,
            client_meta::AdditionalEthV2BeaconBlockV2Data,
            eth::v2::{BeaconBlockPq, EventBlockV2},
        };

        let cache = Cache::new(&crate::store::Config::default()).unwrap();
        let block = |state_root: &str, version: &str| DecoratedEvent {
            data: Some(Data::EthV2BeaconBlockV2(EventBlockV2 {
                message: Some(event_block_v2::Message::PqBlock(BeaconBlockPq {
                    state_root: state_root.into(),
                    ..Default::default()
                })),
                ..Default::default()
            })),
            meta: Some(Meta {
                client: Some(ClientMeta {
                    additional_data: Some(ClientData::EthV2BeaconBlockV2(AdditionalEthV2BeaconBlockV2Data {
                        version: version.into(),
                        ..Default::default()
                    })),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(!filter(&block("0x01", "pq"), &cache).await);
        assert!(filter(&block("0x01", "pq"), &cache).await);
        assert!(!filter(&block("0x02", "pq"), &cache).await);
        assert!(filter(&block("0x03", "gloas"), &cache).await);
    }

    #[test]
    fn multiaddr_ip_takes_third_segment() {
        assert_eq!(multiaddr_ip("/ip4/1.2.3.4/tcp/9000"), Some("1.2.3.4"));
        assert_eq!(multiaddr_ip("/ip4"), None);
    }
}
