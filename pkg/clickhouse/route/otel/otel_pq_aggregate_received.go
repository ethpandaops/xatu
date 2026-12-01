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

	b.appendMetadata(event)
	b.rows++

	return nil
}
