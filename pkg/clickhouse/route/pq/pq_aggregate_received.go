package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqAggregateReceivedTableName, xatu.Event_PQ_AGGREGATE_RECEIVED, func() route.ColumnarBatch { return newpqAggregateReceivedBatch() })
}

func (b *pqAggregateReceivedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqAggregateReceived()
	if err := validate(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	appendEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	b.MessageGossipID.Append(p.GetMessage().GetGossipId())
	appendRef(p.GetAttempt(), &b.AttemptProcessID, &b.AttemptID)
	appendTime(p.GetReceived(), &b.ReceivedDateTime, &b.ReceivedMonoNs, &b.ReceivedProcessID)

	b.appendMetadata(event)
	b.rows++

	return nil
}
