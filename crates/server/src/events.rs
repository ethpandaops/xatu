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

/// Whether `data` is the payload of event `name`, or `None` when the server
/// does not ingest `name`.
#[allow(deprecated, reason = "deprecated event payloads are still ingested")]
fn payload_matches(name: event::Name, data: Option<&Data>) -> Option<bool> {
    use event::Name as N;
    Some(match name {
        N::BeaconApiEthV1BeaconAttestationReward => {
            matches!(data, Some(Data::EthV1BeaconAttestationReward(_)))
        }
        N::BeaconApiEthV1BeaconBlob => matches!(data, Some(Data::EthV1BeaconBlob(_))),
        N::BeaconApiEthV1BeaconBlobSidecar => matches!(data, Some(Data::EthV1BeaconBlockBlobSidecar(_))),
        N::BeaconApiEthV1BeaconBlockReward => matches!(data, Some(Data::EthV1BeaconBlockReward(_))),
        N::BeaconApiEthV1BeaconCommittee => matches!(data, Some(Data::EthV1BeaconCommittee(_))),
        N::BeaconApiEthV1BeaconPhase0AttestationReward => {
            matches!(data, Some(Data::EthV1BeaconPhase0AttestationReward(_)))
        }
        N::BeaconApiEthV1BeaconPhase0BlockReward => {
            matches!(data, Some(Data::EthV1BeaconPhase0BlockReward(_)))
        }
        N::BeaconApiEthV2BeaconBlockPqAttestationSummary => {
            matches!(data, Some(Data::EthV2BeaconBlockPqAttestationSummary(_)))
        }
        N::BeaconApiEthV1BeaconStateAttestingSet => {
            matches!(data, Some(Data::EthV1BeaconStateAttestingSet(_)))
        }
        N::BeaconApiEthV1BeaconStateBuilder => matches!(data, Some(Data::EthV1BeaconStateBuilder(_))),
        N::BeaconApiEthV1BeaconStatePreregistration => {
            matches!(data, Some(Data::EthV1BeaconStatePreregistration(_)))
        }
        N::BeaconApiEthV1BeaconStateBuilderPendingPayment => {
            matches!(data, Some(Data::EthV1BeaconStateBuilderPendingPayment(_)))
        }
        N::BeaconApiEthV1BeaconStateBuilderPendingWithdrawal => {
            matches!(data, Some(Data::EthV1BeaconStateBuilderPendingWithdrawal(_)))
        }
        N::BeaconApiEthV1BeaconStateExecutionPayloadAvailability => {
            matches!(data, Some(Data::EthV1BeaconStateExecutionPayloadAvailability(_)))
        }
        N::BeaconApiEthV1BeaconStateFinalityCheckpoint => {
            matches!(data, Some(Data::EthV1BeaconStateFinalityCheckpoint(_)))
        }
        N::BeaconApiEthV1BeaconStatePendingConsolidation => {
            matches!(data, Some(Data::EthV1BeaconStatePendingConsolidation(_)))
        }
        N::BeaconApiEthV1BeaconStatePendingDeposit => {
            matches!(data, Some(Data::EthV1BeaconStatePendingDeposit(_)))
        }
        N::BeaconApiEthV1BeaconStatePendingPartialWithdrawal => {
            matches!(data, Some(Data::EthV1BeaconStatePendingPartialWithdrawal(_)))
        }
        N::BeaconApiEthV1BeaconStatePqRegistration => {
            matches!(data, Some(Data::EthV1BeaconStatePqRegistration(_)))
        }
        N::BeaconApiEthV1BeaconStateValidatorPqKey => {
            matches!(data, Some(Data::EthV1BeaconStateValidatorPqKey(_)))
        }
        N::BeaconApiEthV1BeaconStatePtcMember => matches!(data, Some(Data::EthV1BeaconStatePtcMember(_))),
        N::BeaconApiEthV1BeaconStateRandao => matches!(data, Some(Data::EthV1BeaconStateRandao(_))),
        N::BeaconApiEthV1BeaconSyncCommittee => matches!(data, Some(Data::EthV1BeaconSyncCommittee(_))),
        N::BeaconApiEthV1BeaconSyncCommitteeReward => {
            matches!(data, Some(Data::EthV1BeaconSyncCommitteeReward(_)))
        }
        N::BeaconApiEthV1BeaconValidators => matches!(data, Some(Data::EthV1Validators(_))),
        N::BeaconApiEthV1DebugForkChoice => matches!(data, Some(Data::EthV1ForkChoice(_))),
        N::BeaconApiEthV1DebugForkChoiceReorg => matches!(data, Some(Data::EthV1ForkChoiceReorg(_))),
        N::BeaconApiEthV1DebugForkChoiceReorgV2 => matches!(data, Some(Data::EthV1ForkChoiceReorgV2(_))),
        N::BeaconApiEthV1DebugForkChoiceV2 => matches!(data, Some(Data::EthV1ForkChoiceV2(_))),
        N::BeaconApiEthV1EventsAttestation => matches!(data, Some(Data::EthV1EventsAttestation(_))),
        N::BeaconApiEthV1EventsAttestationV2 => matches!(data, Some(Data::EthV1EventsAttestationV2(_))),
        N::BeaconApiEthV1EventsBlobSidecar => matches!(data, Some(Data::EthV1EventsBlobSidecar(_))),
        N::BeaconApiEthV1EventsBlock => matches!(data, Some(Data::EthV1EventsBlock(_))),
        N::BeaconApiEthV1EventsBlockGossip => matches!(data, Some(Data::EthV1EventsBlockGossip(_))),
        N::BeaconApiEthV1EventsBlockV2 => matches!(data, Some(Data::EthV1EventsBlockV2(_))),
        N::BeaconApiEthV1EventsChainReorg => matches!(data, Some(Data::EthV1EventsChainReorg(_))),
        N::BeaconApiEthV1EventsChainReorgV2 => matches!(data, Some(Data::EthV1EventsChainReorgV2(_))),
        N::BeaconApiEthV1EventsContributionAndProof => {
            matches!(data, Some(Data::EthV1EventsContributionAndProof(_)))
        }
        N::BeaconApiEthV1EventsContributionAndProofV2 => {
            matches!(data, Some(Data::EthV1EventsContributionAndProofV2(_)))
        }
        N::BeaconApiEthV1EventsDataColumnSidecar => {
            matches!(data, Some(Data::EthV1EventsDataColumnSidecar(_)))
        }
        N::BeaconApiEthV1EventsExecutionPayload => matches!(data, Some(Data::EthV1EventsExecutionPayload(_))),
        N::BeaconApiEthV1EventsExecutionPayloadAvailable => {
            matches!(data, Some(Data::EthV1EventsExecutionPayloadAvailable(_)))
        }
        N::BeaconApiEthV1EventsExecutionPayloadBid => {
            matches!(data, Some(Data::EthV1EventsExecutionPayloadBid(_)))
        }
        N::BeaconApiEthV1EventsExecutionPayloadGossip => {
            matches!(data, Some(Data::EthV1EventsExecutionPayloadGossip(_)))
        }
        N::BeaconApiEthV1EventsFastConfirmation => matches!(data, Some(Data::EthV1EventsFastConfirmation(_))),
        N::BeaconApiEthV1EventsFinalizedCheckpoint => {
            matches!(data, Some(Data::EthV1EventsFinalizedCheckpoint(_)))
        }
        N::BeaconApiEthV1EventsFinalizedCheckpointV2 => {
            matches!(data, Some(Data::EthV1EventsFinalizedCheckpointV2(_)))
        }
        N::BeaconApiEthV1EventsHead => matches!(data, Some(Data::EthV1EventsHead(_))),
        N::BeaconApiEthV1EventsHeadV2 => matches!(data, Some(Data::EthV1EventsHeadV2(_))),
        N::BeaconApiEthV1EventsHeadV3 => matches!(data, Some(Data::EthV1EventsHeadV3(_))),
        N::BeaconApiEthV1EventsPayloadAttestation => {
            matches!(data, Some(Data::EthV1EventsPayloadAttestation(_)))
        }
        N::BeaconApiEthV1EventsProposerPreferences => {
            matches!(data, Some(Data::EthV1EventsProposerPreferences(_)))
        }
        N::BeaconApiEthV1EventsVoluntaryExit => matches!(data, Some(Data::EthV1EventsVoluntaryExit(_))),
        N::BeaconApiEthV1EventsVoluntaryExitV2 => matches!(data, Some(Data::EthV1EventsVoluntaryExitV2(_))),
        N::BeaconApiEthV1ProposerDuty => matches!(data, Some(Data::EthV1ProposerDuty(_))),
        N::BeaconApiEthV1ValidatorAttestationData => {
            matches!(data, Some(Data::EthV1ValidatorAttestationData(_)))
        }
        N::BeaconApiEthV2BeaconBlock => matches!(data, Some(Data::EthV2BeaconBlock(_))),
        N::BeaconApiEthV2BeaconBlockAccessList => matches!(data, Some(Data::EthV2BeaconBlockAccessList(_))),
        N::BeaconApiEthV2BeaconBlockAccessListSummary => {
            matches!(data, Some(Data::EthV2BeaconBlockAccessListSummary(_)))
        }
        N::BeaconApiEthV2BeaconBlockAttesterSlashing => {
            matches!(data, Some(Data::EthV2BeaconBlockAttesterSlashing(_)))
        }
        N::BeaconApiEthV2BeaconBlockBlsToExecutionChange => {
            matches!(data, Some(Data::EthV2BeaconBlockBlsToExecutionChange(_)))
        }
        N::BeaconApiEthV2BeaconBlockDeposit => matches!(data, Some(Data::EthV2BeaconBlockDeposit(_))),
        N::BeaconApiEthV2BeaconBlockElaboratedAttestation => {
            matches!(data, Some(Data::EthV2BeaconBlockElaboratedAttestation(_)))
        }
        N::BeaconApiEthV2BeaconBlockExecutionPayloadBid => {
            matches!(data, Some(Data::EthV2BeaconBlockExecutionPayloadBid(_)))
        }
        N::BeaconApiEthV2BeaconBlockExecutionRequestBuilderDeposit => matches!(
            data,
            Some(Data::EthV2BeaconBlockExecutionRequestBuilderDeposit(_))
        ),
        N::BeaconApiEthV2BeaconBlockExecutionRequestBuilderExit => {
            matches!(data, Some(Data::EthV2BeaconBlockExecutionRequestBuilderExit(_)))
        }
        N::BeaconApiEthV2BeaconBlockExecutionRequestVoluntaryExit => {
            matches!(data, Some(Data::EthV2BeaconBlockExecutionRequestVoluntaryExit(_)))
        }
        N::BeaconApiEthV2BeaconBlockExecutionRequestValidatorPreregistration => {
            matches!(
                data,
                Some(Data::EthV2BeaconBlockExecutionRequestValidatorPreregistration(_))
            )
        }
        N::BeaconApiEthV2BeaconBlockExecutionRequestBuilderPreregistration => {
            matches!(
                data,
                Some(Data::EthV2BeaconBlockExecutionRequestBuilderPreregistration(_))
            )
        }
        N::BeaconApiEthV2BeaconBlockExecutionRequestBuilderPqRegistration => matches!(
            data,
            Some(Data::EthV2BeaconBlockExecutionRequestBuilderPqRegistration(_))
        ),
        N::BeaconApiEthV2BeaconBlockExecutionRequestConsolidation => {
            matches!(data, Some(Data::EthV2BeaconBlockExecutionRequestConsolidation(_)))
        }
        N::BeaconApiEthV2BeaconBlockExecutionRequestDeposit => {
            matches!(data, Some(Data::EthV2BeaconBlockExecutionRequestDeposit(_)))
        }
        N::BeaconApiEthV2BeaconBlockExecutionRequestValidatorPqRegistration => matches!(
            data,
            Some(Data::EthV2BeaconBlockExecutionRequestValidatorPqRegistration(_))
        ),
        N::BeaconApiEthV2BeaconBlockExecutionRequestWithdrawal => {
            matches!(data, Some(Data::EthV2BeaconBlockExecutionRequestWithdrawal(_)))
        }
        N::BeaconApiEthV2BeaconBlockExecutionTransaction => {
            matches!(data, Some(Data::EthV2BeaconBlockExecutionTransaction(_)))
        }
        N::BeaconApiEthV2BeaconBlockGraffiti => matches!(data, Some(Data::EthV2BeaconBlockGraffiti(_))),
        N::BeaconApiEthV2BeaconBlockPayloadAttestation => {
            matches!(data, Some(Data::EthV2BeaconBlockPayloadAttestation(_)))
        }
        N::BeaconApiEthV2BeaconBlockProposerSlashing => {
            matches!(data, Some(Data::EthV2BeaconBlockProposerSlashing(_)))
        }
        N::BeaconApiEthV2BeaconBlockSyncAggregate => {
            matches!(data, Some(Data::EthV2BeaconBlockSyncAggregate(_)))
        }
        N::BeaconApiEthV2BeaconBlockV2 => matches!(data, Some(Data::EthV2BeaconBlockV2(_))),
        N::BeaconApiEthV2BeaconBlockVoluntaryExit => {
            matches!(data, Some(Data::EthV2BeaconBlockVoluntaryExit(_)))
        }
        N::BeaconApiEthV2BeaconBlockWithdrawal => matches!(data, Some(Data::EthV2BeaconBlockWithdrawal(_))),
        N::BeaconApiEthV3ValidatorBlock => matches!(data, Some(Data::EthV3ValidatorBlock(_))),
        N::BeaconP2pAttestation => matches!(data, Some(Data::BeaconP2pAttestation(_))),
        N::BeaconSyntheticBuilderPendingPaymentSettlement => matches!(
            data,
            Some(Data::BeaconSyntheticBuilderPendingPaymentSettlement(_))
        ),
        N::BeaconSyntheticPayloadAttestationProcessed => {
            matches!(data, Some(Data::BeaconSyntheticPayloadAttestationProcessed(_)))
        }
        N::BeaconSyntheticPayloadStatusResolved => {
            matches!(data, Some(Data::BeaconSyntheticPayloadStatusResolved(_)))
        }
        N::ConsensusEngineApiGetBlobs => matches!(data, Some(Data::ConsensusEngineApiGetBlobs(_))),
        N::ConsensusEngineApiNewPayload => matches!(data, Some(Data::ConsensusEngineApiNewPayload(_))),
        N::ExecutionBlockMetrics => matches!(data, Some(Data::ExecutionBlockMetrics(_))),
        N::ExecutionEngineGetBlobs => matches!(data, Some(Data::ExecutionEngineGetBlobs(_))),
        N::ExecutionEngineNewPayload => matches!(data, Some(Data::ExecutionEngineNewPayload(_))),
        N::ExecutionMptDepth => matches!(data, Some(Data::ExecutionMptDepth(_))),
        N::ExecutionStateSize => matches!(data, Some(Data::ExecutionStateSize(_))),
        N::ExecutionStateSizeDelta => matches!(data, Some(Data::ExecutionStateSizeDelta(_))),
        N::Libp2pTraceAddPeer => matches!(data, Some(Data::Libp2pTraceAddPeer(_))),
        N::Libp2pTraceConnected => matches!(data, Some(Data::Libp2pTraceConnected(_))),
        N::Libp2pTraceDataColumnCompleted => matches!(data, Some(Data::Libp2pTraceDataColumnCompleted(_))),
        N::Libp2pTraceDeliverMessage => matches!(data, Some(Data::Libp2pTraceDeliverMessage(_))),
        N::Libp2pTraceDisconnected => matches!(data, Some(Data::Libp2pTraceDisconnected(_))),
        N::Libp2pTraceDropRpc => matches!(data, Some(Data::Libp2pTraceDropRpc(_))),
        N::Libp2pTraceDuplicateMessage => matches!(data, Some(Data::Libp2pTraceDuplicateMessage(_))),
        N::Libp2pTraceGoodbye => matches!(data, Some(Data::Libp2pTraceGoodbye(_))),
        N::Libp2pTraceGossipsubAggregateAndProof => {
            matches!(data, Some(Data::Libp2pTraceGossipsubAggregateAndProof(_)))
        }
        N::Libp2pTraceGossipsubAttesterSlashing => {
            matches!(data, Some(Data::Libp2pTraceGossipsubAttesterSlashing(_)))
        }
        N::Libp2pTraceGossipsubBeaconAttestation => {
            matches!(data, Some(Data::Libp2pTraceGossipsubBeaconAttestation(_)))
        }
        N::Libp2pTraceGossipsubBeaconBlock => matches!(data, Some(Data::Libp2pTraceGossipsubBeaconBlock(_))),
        N::Libp2pTraceGossipsubBlobSidecar => matches!(data, Some(Data::Libp2pTraceGossipsubBlobSidecar(_))),
        N::Libp2pTraceGossipsubBlsToExecutionChange => {
            matches!(data, Some(Data::Libp2pTraceGossipsubBlsToExecutionChange(_)))
        }
        N::Libp2pTraceGossipsubDataColumnSidecar => {
            matches!(data, Some(Data::Libp2pTraceGossipsubDataColumnSidecar(_)))
        }
        N::Libp2pTraceGossipsubExecutionPayloadBid => {
            matches!(data, Some(Data::Libp2pTraceGossipsubExecutionPayloadBid(_)))
        }
        N::Libp2pTraceGossipsubExecutionPayloadEnvelope => {
            matches!(data, Some(Data::Libp2pTraceGossipsubExecutionPayloadEnvelope(_)))
        }
        N::Libp2pTraceGossipsubMessagePayload => {
            matches!(data, Some(Data::Libp2pTraceGossipsubMessagePayload(_)))
        }
        N::Libp2pTraceGossipsubPartialDataColumn => {
            matches!(data, Some(Data::Libp2pTraceGossipsubPartialDataColumn(_)))
        }
        N::Libp2pTraceGossipsubPartialDataColumnOutcome => {
            matches!(data, Some(Data::Libp2pTraceGossipsubPartialDataColumnOutcome(_)))
        }
        N::Libp2pTraceGossipsubPayloadAttestationMessage => {
            matches!(data, Some(Data::Libp2pTraceGossipsubPayloadAttestationMessage(_)))
        }
        N::Libp2pTraceGossipsubProposerPreferences => {
            matches!(data, Some(Data::Libp2pTraceGossipsubProposerPreferences(_)))
        }
        N::Libp2pTraceGossipsubProposerSlashing => {
            matches!(data, Some(Data::Libp2pTraceGossipsubProposerSlashing(_)))
        }
        N::Libp2pTraceGossipsubVoluntaryExit => {
            matches!(data, Some(Data::Libp2pTraceGossipsubVoluntaryExit(_)))
        }
        N::Libp2pTraceGraft => matches!(data, Some(Data::Libp2pTraceGraft(_))),
        N::Libp2pTraceHandleMetadata => matches!(data, Some(Data::Libp2pTraceHandleMetadata(_))),
        N::Libp2pTraceHandleStatus => matches!(data, Some(Data::Libp2pTraceHandleStatus(_))),
        N::Libp2pTraceIdentify => matches!(data, Some(Data::Libp2pTraceIdentify(_))),
        N::Libp2pTraceJoin => matches!(data, Some(Data::Libp2pTraceJoin(_))),
        N::Libp2pTraceLeave => matches!(data, Some(Data::Libp2pTraceLeave(_))),
        N::Libp2pTracePrune => matches!(data, Some(Data::Libp2pTracePrune(_))),
        N::Libp2pTracePublishMessage => matches!(data, Some(Data::Libp2pTracePublishMessage(_))),
        N::Libp2pTraceRecvRpc => matches!(data, Some(Data::Libp2pTraceRecvRpc(_))),
        N::Libp2pTraceRejectMessage => matches!(data, Some(Data::Libp2pTraceRejectMessage(_))),
        N::Libp2pTraceRemovePeer => matches!(data, Some(Data::Libp2pTraceRemovePeer(_))),
        N::Libp2pTraceRpcDataColumnCustodyProbe => {
            matches!(data, Some(Data::Libp2pTraceRpcDataColumnCustodyProbe(_)))
        }
        N::Libp2pTraceRpcMetaControlGraft => matches!(data, Some(Data::Libp2pTraceRpcMetaControlGraft(_))),
        N::Libp2pTraceRpcMetaControlIdontwant => {
            matches!(data, Some(Data::Libp2pTraceRpcMetaControlIdontwant(_)))
        }
        N::Libp2pTraceRpcMetaControlIhave => matches!(data, Some(Data::Libp2pTraceRpcMetaControlIhave(_))),
        N::Libp2pTraceRpcMetaControlIwant => matches!(data, Some(Data::Libp2pTraceRpcMetaControlIwant(_))),
        N::Libp2pTraceRpcMetaControlPrune => matches!(data, Some(Data::Libp2pTraceRpcMetaControlPrune(_))),
        N::Libp2pTraceRpcMetaMessage => matches!(data, Some(Data::Libp2pTraceRpcMetaMessage(_))),
        N::Libp2pTraceRpcMetaSubscription => matches!(data, Some(Data::Libp2pTraceRpcMetaSubscription(_))),
        N::Libp2pTraceSendRpc => matches!(data, Some(Data::Libp2pTraceSendRpc(_))),
        N::Libp2pTraceSyntheticHeartbeat => matches!(data, Some(Data::Libp2pTraceSyntheticHeartbeat(_))),
        N::MempoolBlobTransactionAnnouncement => {
            matches!(data, Some(Data::MempoolBlobTransactionAnnouncement(_)))
        }
        N::MempoolTransaction => matches!(data, Some(Data::MempoolTransaction(_))),
        N::MempoolTransactionRemoved => matches!(data, Some(Data::MempoolTransactionRemoved(_))),
        N::MempoolTransactionV2 => matches!(data, Some(Data::MempoolTransactionV2(_))),
        N::MevRelayBidTraceBuilderBlockSubmission => {
            matches!(data, Some(Data::MevRelayBidTraceBuilderBlockSubmission(_)))
        }
        N::MevRelayProposerPayloadDelivered => matches!(data, Some(Data::MevRelayPayloadDelivered(_))),
        N::MevRelayValidatorRegistration => matches!(data, Some(Data::MevRelayValidatorRegistration(_))),
        N::NodeRecordConsensus => matches!(data, Some(Data::NodeRecordConsensus(_))),
        N::NodeRecordExecution => matches!(data, Some(Data::NodeRecordExecution(_))),
        N::BeaconApiEthV1EventsUnknown
        | N::Libp2pTraceUnknown
        | N::ExecutionCanonicalBlock
        | N::ExecutionCanonicalTransaction
        | N::ExecutionCanonicalLogs
        | N::ExecutionCanonicalTraces
        | N::ExecutionCanonicalNativeTransfers
        | N::ExecutionCanonicalErc20Transfers
        | N::ExecutionCanonicalErc721Transfers
        | N::ExecutionCanonicalContracts
        | N::ExecutionCanonicalBalanceDiffs
        | N::ExecutionCanonicalStorageDiffs
        | N::ExecutionCanonicalNonceDiffs
        | N::ExecutionCanonicalBalanceReads
        | N::ExecutionCanonicalStorageReads
        | N::ExecutionCanonicalNonceReads
        | N::ExecutionCanonicalFourByteCounts
        | N::ExecutionCanonicalAddressAppearances
        | N::ExecutionCanonicalBalStorageChanges
        | N::ExecutionCanonicalBalStorageReads
        | N::ExecutionCanonicalBalBalanceChanges
        | N::ExecutionCanonicalBalNonceChanges
        | N::ExecutionCanonicalBalCodeChanges
        | N::ExecutionCanonicalBalAccounts
        | N::ExecutionCanonicalCodeDiffs
        | N::ExecutionCanonicalReceipts
        | N::ExecutionCanonicalWithdrawals
        | N::ExecutionCanonicalTransactionGas => return None,
        N::OtelPqContext => matches!(data, Some(Data::OtelPqContext(_))),
        N::OtelPqAggregateReceived => matches!(data, Some(Data::OtelPqAggregateReceived(_))),
        N::OtelPqAggregateReceiveIncomplete => {
            matches!(data, Some(Data::OtelPqAggregateReceiveIncomplete(_)))
        }
        N::OtelPqWapService => matches!(data, Some(Data::OtelPqWapService(_))),
        N::OtelOrbitContext => matches!(data, Some(Data::OtelOrbitContext(_))),
        N::OtelOrbitDutyScheduled => matches!(data, Some(Data::OtelOrbitDutyScheduled(_))),
        N::OtelOrbitDutyCompleted => matches!(data, Some(Data::OtelOrbitDutyCompleted(_))),
        N::OtelOrbitProposalAttempt => matches!(data, Some(Data::OtelOrbitProposalAttempt(_))),
        N::OtelOrbitBlockVerification => matches!(data, Some(Data::OtelOrbitBlockVerification(_))),
        N::OtelPqAggregateProcessed => matches!(data, Some(Data::OtelPqAggregateProcessed(_))),
        N::OtelPqAggregatePublished => matches!(data, Some(Data::OtelPqAggregatePublished(_))),
        N::OtelPqValidationBatch => matches!(data, Some(Data::OtelPqValidationBatch(_))),
        N::OtelPqOperationAdmitted => matches!(data, Some(Data::OtelPqOperationAdmitted(_))),
        N::OtelPqOperationCompleted => matches!(data, Some(Data::OtelPqOperationCompleted(_))),
        N::OtelPqDutyScheduled => matches!(data, Some(Data::OtelPqDutyScheduled(_))),
        N::OtelPqDutyCompleted => matches!(data, Some(Data::OtelPqDutyCompleted(_))),
        N::OtelPqAggregateTraffic => matches!(data, Some(Data::OtelPqAggregateTraffic(_))),
        N::OtelClContext => matches!(data, Some(Data::OtelClContext(_))),
        N::OtelClObjectPublished => matches!(data, Some(Data::OtelClObjectPublished(_))),
        N::OtelClObjectReceived => matches!(data, Some(Data::OtelClObjectReceived(_))),
        N::OtelClObjectProcessed => matches!(data, Some(Data::OtelClObjectProcessed(_))),
        N::OtelClObjectStage => matches!(data, Some(Data::OtelClObjectStage(_))),
        N::OtelClTrafficContext => matches!(data, Some(Data::OtelClTrafficContext(_))),
        N::OtelClTrafficObjectBytes => matches!(data, Some(Data::OtelClTrafficObjectBytes(_))),
        N::OtelClAttestationSubscription => matches!(data, Some(Data::OtelClAttestationSubscription(_))),
        N::OtelPqAggregatePublication => matches!(data, Some(Data::OtelPqAggregatePublication(_))),
        N::OtelClObjectPublication => matches!(data, Some(Data::OtelClObjectPublication(_))),
        N::OtelMetricsSum => matches!(data, Some(Data::OtelMetricsSum(_))),
        N::OtelMetricsGauge => matches!(data, Some(Data::OtelMetricsGauge(_))),
        N::OtelMetricsHistogram => matches!(data, Some(Data::OtelMetricsHistogram(_))),
    })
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
    match event::Name::from_str_name(name).and_then(|n| payload_matches(n, data)) {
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
        ("gloas" | "heze", M::GloasBlock(b)) => b.state_root.root(),
        ("pq", M::PqBlock(b)) if pq => b.state_root.root(),
        _ => return None,
    })
}

const BLOCK_TTL: Duration = Duration::from_mins(30);

/// What the ingester does with an event after block deduplication.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Keep,
    /// Keep the event, the first copy of its block, which claimed this cache key. Release the
    /// claim when the event is not stored, so a resent copy is not dropped as a duplicate.
    KeepClaimed(String),
    Drop,
}

async fn claim_block(cache: &Cache, hash: &str, version: &str) -> Verdict {
    let key = format!("beacon_block:{hash}");
    match cache.set_if_absent(&key, version, BLOCK_TTL).await {
        Ok(true) => Verdict::KeepClaimed(key),
        Ok(false) => Verdict::Drop,
        Err(e) => {
            tracing::error!(error = %e, "failed to retrieve from cache");
            Verdict::Keep
        }
    }
}

/// Drops duplicate and malformed blocks.
#[allow(deprecated, reason = "deprecated event payloads are still ingested")]
pub async fn filter(ev: &DecoratedEvent, cache: &Cache) -> Verdict {
    match (ev.data.as_ref(), client_data(ev)) {
        (Some(Data::EthV2BeaconBlock(d)), Some(ClientData::EthV2BeaconBlock(a))) => {
            let version = a.version.as_str();
            match v1_state_root(version, d.message.as_ref()) {
                Some(hash) if !hash.is_empty() => claim_block(cache, hash, version).await,
                _ => Verdict::Drop,
            }
        }
        (Some(Data::EthV2BeaconBlockV2(d)), Some(ClientData::EthV2BeaconBlockV2(a))) => {
            let version = a.version.as_str();
            match v2_state_root(version, d.message.as_ref(), true) {
                Some(hash) if !hash.is_empty() && a.finalized_when_requested => Verdict::Keep,
                Some(hash) if !hash.is_empty() => claim_block(cache, hash, version).await,
                _ => Verdict::Drop,
            }
        }
        (Some(Data::EthV3ValidatorBlock(d)), Some(ClientData::EthV3ValidatorBlock(a))) => {
            if v2_state_root(&a.version, d.message.as_ref(), false).is_none_or(str::is_empty) {
                Verdict::Drop
            } else {
                Verdict::Keep
            }
        }
        (Some(Data::EthV2BeaconBlock(_) | Data::EthV2BeaconBlockV2(_) | Data::EthV3ValidatorBlock(_)), _) => {
            Verdict::Drop
        }
        _ => Verdict::Keep,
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

fn node_record_endpoint<const N: usize>(
    geo: Option<&Provider>,
    ep: &Endpoint,
    ip: &mut Option<StringValue>,
    ports: [(&mut Option<UInt32Value>, Option<u32>); N],
    has_ipv6: &mut Option<BoolValue>,
) -> Option<xatu_proto::xatu::server_meta::Geo> {
    if let Some(value) = &ep.ip {
        *ip = Some(StringValue { value: value.clone() });
        for (field, port) in ports {
            if let Some(value) = port {
                *field = Some(UInt32Value { value });
            }
        }
    }
    let ip = ip.as_ref()?.value.clone();
    if ep.has_ipv6 {
        *has_ipv6 = Some(BoolValue { value: true });
    }
    node_record_geo(geo, &ip)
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
        Some(Data::NodeRecordConsensus(d)) => enr_endpoint(sv(d.enr.as_ref()))
            .and_then(|(_, ep)| {
                let ports = [(&mut d.tcp, ep.tcp), (&mut d.udp, ep.udp), (&mut d.quic, ep.quic)];
                node_record_endpoint(geo, &ep, &mut d.ip, ports, &mut d.has_ipv6)
            })
            .map(|g| ServerData::NodeRecordConsensus(AdditionalNodeRecordConsensusData { geo: Some(g) })),
        Some(Data::NodeRecordExecution(d)) => enr_endpoint(sv(d.enr.as_ref()))
            .and_then(|(parsed, ep)| {
                d.node_id = Some(StringValue {
                    value: parsed.node_id,
                });
                let ports = [(&mut d.tcp, ep.tcp), (&mut d.udp, ep.udp)];
                node_record_endpoint(geo, &ep, &mut d.ip, ports, &mut d.has_ipv6)
            })
            .map(|g| ServerData::NodeRecordExecution(AdditionalNodeRecordExecutionData { geo: Some(g) })),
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
    fn execution_canonical_data_is_unknown() {
        for name in [
            "EXECUTION_CANONICAL_BLOCK",
            "EXECUTION_CANONICAL_TRANSACTION",
            "EXECUTION_CANONICAL_LOGS",
            "EXECUTION_CANONICAL_ADDRESS_APPEARANCES",
        ] {
            assert!(event::Name::from_str_name(name).is_some(), "{name}");
            assert!(matches!(
                validate(name, &DecoratedEvent::default()),
                Err(RouteError::Unknown(_))
            ));
        }
    }

    fn block(version: &str) -> DecoratedEvent {
        serde_json::from_value(serde_json::json!({
            "event": {"name": "BEACON_API_ETH_V2_BEACON_BLOCK_V2"},
            "meta": {"client": {"BEACON_API_ETH_V2_BEACON_BLOCK_V2": {"version": version}}},
            "BEACON_API_ETH_V2_BEACON_BLOCK_V2": {"GLOAS": {"state_root": "0x01"}}
        }))
        .unwrap()
    }

    #[tokio::test]
    async fn heze_blocks_in_the_gloas_message_are_kept_once() {
        let cache = Cache::new(&crate::store::Config::default()).unwrap();
        assert_eq!(
            filter(&block("heze"), &cache).await,
            Verdict::KeepClaimed("beacon_block:0x01".into())
        );
        assert_eq!(filter(&block("heze"), &cache).await, Verdict::Drop);
        assert_eq!(filter(&block("fulu"), &cache).await, Verdict::Drop);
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
        assert_eq!(filter(&ev, &cache).await, Verdict::Keep);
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
        assert_eq!(
            filter(&block("0x01", "pq"), &cache).await,
            Verdict::KeepClaimed("beacon_block:0x01".into())
        );
        assert_eq!(filter(&block("0x01", "pq"), &cache).await, Verdict::Drop);
        assert_eq!(
            filter(&block("0x02", "pq"), &cache).await,
            Verdict::KeepClaimed("beacon_block:0x02".into())
        );
        assert_eq!(filter(&block("0x03", "gloas"), &cache).await, Verdict::Drop);
    }

    #[test]
    fn multiaddr_ip_takes_third_segment() {
        assert_eq!(multiaddr_ip("/ip4/1.2.3.4/tcp/9000"), Some("1.2.3.4"));
        assert_eq!(multiaddr_ip("/ip4"), None);
    }
}
