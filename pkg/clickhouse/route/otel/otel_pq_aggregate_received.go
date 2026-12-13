package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqAggregateReceivedTableName, xatu.Event_OTEL_PQ_AGGREGATE_RECEIVED, func() route.ColumnarBatch { return newotelPqAggregateReceivedBatch() })
}

func (b *otelPqAggregateReceivedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqAggregateReceived()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	b.MessageGossipID.Append(p.GetMessage().GetGossipId())
	appendPQRef(p.GetAttempt(), &b.AttemptProcessID, &b.AttemptID)
	appendPQTime(p.GetReceived(), &b.ReceivedDateTime, &b.ReceivedMonoNs, &b.ReceivedProcessID)

	message := p.GetMessage()
	b.MessageTransport.Append(nullString(message.GetTransport()))
	b.MessageGossipMessageID.Append(nullString(message.GetGossipMessageId()))
	b.MessageSlot.Append(nullUInt(message.GetSlot()))
	b.MessageAggregatorIndex.Append(nullUInt(message.GetAggregatorIndex()))
	b.MessageWoofHeaderRoot.Append(nullFixed(message.GetWoofHeaderRoot()))
	b.TrackingProcessID.Append(nullString(p.GetTracking().GetProcessId()))
	b.TrackingID.Append(nullString(p.GetTracking().GetId()))
	appendPQNullablePoint(p.GetReconstructionReady(), b.ReconstructionReadyDateTime, b.ReconstructionReadyMonoNs, b.ReconstructionReadyProcessID, b.ReconstructionReadyMissing)
	progress := p.GetWaggleProgress()
	b.WaggleProgressFormat.Append(nullString(progress.GetFormat()))
	appendPQNullablePoint(progress.GetHeaderReady(), b.WaggleProgressHeaderReadyDateTime, b.WaggleProgressHeaderReadyMonoNs, b.WaggleProgressHeaderReadyProcessID, b.WaggleProgressHeaderReadyMissing)
	appendPQNullablePoint(progress.GetFirstValidPiece(), b.WaggleProgressFirstValidPieceDateTime, b.WaggleProgressFirstValidPieceMonoNs, b.WaggleProgressFirstValidPieceProcessID, b.WaggleProgressFirstValidPieceMissing)
	b.WaggleProgressPieceOffsetsUs.Append(append([]uint32{}, progress.GetPieceOffsetsUs()...))

	wap := p.GetWapRequests()
	b.WapRequestsStartedDateTime.Append(nullDateTime(wap.GetStarted().GetUnixNs()))
	b.WapRequestsStartedMonoNs.Append(nullUInt(wap.GetStarted().GetMonoNs()))
	b.WapRequestsStartedProcessID.Append(nullString(wap.GetStarted().GetProcessId()))
	b.WapRequestsSample.Append(nullString(wap.GetSample()))
	b.WapRequestsFirstAvailableUs.Append(wap.GetFirstAvailableUs())
	b.WapRequestsFirstAvailableUsMissing.Append(nullString(wap.GetFirstAvailableUsMissing()))
	b.WapRequestsFirstRequestUs.Append(wap.GetFirstRequestUs())
	b.WapRequestsFirstWriteUs.Append(wap.GetFirstWriteUs())
	b.WapRequestsFirstWriteUsMissing.Append(nullString(wap.GetFirstWriteUsMissing()))
	b.WapRequestsProvidersAtRequest.Append(wapCounts(wap.GetProvidersAtRequest()))
	b.WapRequestsProvidersAtRequestMissing.Append(nullString(wap.GetProvidersAtRequestMissing()))
	b.WapRequestsRetries.Append(wapCounts(wap.GetRetries()))
	b.WapRequestsRetriesMissing.Append(nullString(wap.GetRetriesMissing()))
	b.WapRequestsTimeouts.Append(wapCounts(wap.GetTimeouts()))
	b.WapRequestsTimeoutsMissing.Append(nullString(wap.GetTimeoutsMissing()))
	b.WapRequestsFirstWriteTags.Append(wap.GetFirstWriteTags())

	acceleration := p.GetWapAcceleration()
	b.WapAccelerationStrategy.Append(nullString(acceleration.GetStrategy()))
	b.WapAccelerationDutyProcessID.Append(nullString(acceleration.GetDuty().GetProcessId()))
	b.WapAccelerationDutyID.Append(nullString(acceleration.GetDuty().GetId()))
	b.WapAccelerationDutyMissing.Append(nullString(acceleration.GetDutyMissing()))
	b.WapAccelerationDutyRevision.Append(nullUInt(acceleration.GetDutyRevision()))
	b.WapAccelerationCommitteeIndex.Append(nullUInt(acceleration.GetCommitteeIndex()))
	b.WapAccelerationEligibleAtDateTime.Append(nullDateTime(acceleration.GetEligibleAt().GetUnixNs()))
	b.WapAccelerationEligibleAtMonoNs.Append(nullUInt(acceleration.GetEligibleAt().GetMonoNs()))
	b.WapAccelerationEligibleAtProcessID.Append(nullString(acceleration.GetEligibleAt().GetProcessId()))
	b.WapAccelerationActivatedAtDateTime.Append(nullDateTime(acceleration.GetActivatedAt().GetUnixNs()))
	b.WapAccelerationActivatedAtMonoNs.Append(nullUInt(acceleration.GetActivatedAt().GetMonoNs()))
	b.WapAccelerationActivatedAtProcessID.Append(nullString(acceleration.GetActivatedAt().GetProcessId()))
	b.WapAccelerationEndedAtDateTime.Append(nullDateTime(acceleration.GetEndedAt().GetUnixNs()))
	b.WapAccelerationEndedAtMonoNs.Append(nullUInt(acceleration.GetEndedAt().GetMonoNs()))
	b.WapAccelerationEndedAtProcessID.Append(nullString(acceleration.GetEndedAt().GetProcessId()))
	b.WapAccelerationTermination.Append(nullString(acceleration.GetTermination()))
	b.WapAccelerationMaxOutstandingPerPeer.Append(nullUInt(acceleration.GetMaxOutstandingPerPeer()))
	b.WapAccelerationPiecesRemaining.Append(nullUInt(acceleration.GetPiecesRemaining()))
	b.WapAccelerationMaxProviderCoverageAtEligibility.Append(nullUInt(acceleration.GetMaxProviderCoverageAtEligibility()))
	b.WapAccelerationMaxProviderCoverageAtEligibilityMissing.Append(nullString(acceleration.GetMaxProviderCoverageAtEligibilityMissing()))
	b.WapAccelerationPiecesRemainingAtActivation.Append(nullUInt(acceleration.GetPiecesRemainingAtActivation()))
	b.WapAccelerationMaxProviderCoverageAtActivation.Append(nullUInt(acceleration.GetMaxProviderCoverageAtActivation()))
	b.WapAccelerationMaxProviderCoverageAtActivationMissing.Append(nullString(acceleration.GetMaxProviderCoverageAtActivationMissing()))
	b.WapAccelerationAcceleratedRequests.Append(nullString(acceleration.GetAcceleratedRequests()))
	b.WapAccelerationRedundantRequests.Append(nullString(acceleration.GetRedundantRequests()))
	b.WapAccelerationDistinctProvidersUsed.Append(nullUInt(acceleration.GetDistinctProvidersUsed()))
	b.WapAccelerationFirstRequestBatchSize.Append(wapCounts(acceleration.GetFirstRequestBatchSize()))
	b.WapAccelerationFirstRequestBatchSizeMissing.Append(nullString(acceleration.GetFirstRequestBatchSizeMissing()))
	b.WapAccelerationAdvertisingProviders.Append(wapCounts(acceleration.GetAdvertisingProviders()))
	b.WapAccelerationAdvertisingProvidersMissing.Append(nullString(acceleration.GetAdvertisingProvidersMissing()))
	b.WapAccelerationMaxConcurrentRequests.Append(wapCounts(acceleration.GetMaxConcurrentRequests()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
