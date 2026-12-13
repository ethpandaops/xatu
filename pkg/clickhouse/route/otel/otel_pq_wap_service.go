package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqWapServiceTableName, xatu.Event_OTEL_PQ_WAP_SERVICE, func() route.ColumnarBatch {
		return newotelPqWapServiceBatch()
	})
}

func (b *otelPqWapServiceBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqWapService()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	indices := make([]uint8, len(p.GetRequestedIndices()))
	for i, index := range p.GetRequestedIndices() {
		indices[i] = uint8(index) //nolint:gosec // Sentry bounds native piece indices to 0–63.
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)

	message := p.GetMessage()
	b.MessageTopic.Append(message.GetTopic())
	b.MessageTransport.Append(message.GetTransport())
	b.MessageSlot.Append(message.GetSlot().GetValue())
	b.MessageAggregatorIndex.Append(message.GetAggregatorIndex().GetValue())
	b.MessageWoofHeaderRoot.Append([]byte(message.GetWoofHeaderRoot()))

	appendPQTime(p.GetRequestReceived(), &b.RequestReceivedDateTime, &b.RequestReceivedMonoNs, &b.RequestReceivedProcessID)
	b.RequestedIndices.Append(indices)
	b.ResponseOffsetsUs.Append(p.GetResponseOffsetsUs())
	b.RequestTag.Append(nullString(p.GetRequestTag()))
	appendPQTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs, &b.TerminalProcessID)

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
