package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClAttestationSubscriptionTableName, xatu.Event_OTEL_CL_ATTESTATION_SUBSCRIPTION, func() route.ColumnarBatch {
		return newotelClAttestationSubscriptionBatch()
	})
}

func (b *otelClAttestationSubscriptionBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClAttestationSubscription()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.ForkDigest.Append([]byte(p.GetForkDigest()))
	b.SubscriptionSeq.Append(p.GetSubscriptionSeq().GetValue())
	b.Operation.Append(p.GetOperation())
	b.Subnets.Append(p.GetSubnets())
	appendCLTime(p.GetObserved(), &b.ObservedDateTime, &b.ObservedMonoNs)

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
