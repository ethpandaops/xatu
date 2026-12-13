package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqAggregateReceiveIncompleteTableName, xatu.Event_OTEL_PQ_AGGREGATE_RECEIVE_INCOMPLETE, func() route.ColumnarBatch { return newotelPqAggregateReceiveIncompleteBatch() })
}

func (b *otelPqAggregateReceiveIncompleteBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqAggregateReceiveIncomplete()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	appendPQRef(p.GetTracking(), &b.TrackingProcessID, &b.TrackingID)
	appendPQTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs, &b.TerminalProcessID)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())

	message := p.GetMessage()
	b.MessageTransport.Append(message.GetTransport())
	b.MessageGossipMessageID.Append(nullString(message.GetGossipMessageId()))
	b.MessageSlot.Append(nullUInt(message.GetSlot()))
	b.MessageAggregatorIndex.Append(nullUInt(message.GetAggregatorIndex()))
	b.MessageWoofHeaderRoot.Append(nullFixed(message.GetWoofHeaderRoot()))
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

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
