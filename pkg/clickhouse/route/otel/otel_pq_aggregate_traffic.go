package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqAggregateTrafficTableName, xatu.Event_OTEL_PQ_AGGREGATE_TRAFFIC, func() route.ColumnarBatch { return newotelPqAggregateTrafficBatch() })
}

func (b *otelPqAggregateTrafficBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqAggregateTraffic()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.Topic.Append(p.GetTopic())
	appendPQTime(p.GetWindowStart(), &b.WindowStartDateTime, &b.WindowStartMonoNs, &b.WindowStartProcessID)
	b.BucketNs.Append(p.GetBucketNs().GetValue())
	b.RxScopeCodeLocation.Append(p.GetRxScope().GetCodeLocation())
	b.RxScopePayloadEncoding.Append(p.GetRxScope().GetPayloadEncoding())
	b.RxScopeCopyBasis.Append(p.GetRxScope().GetCopyBasis())
	b.TxScopeCodeLocation.Append(p.GetTxScope().GetCodeLocation())
	b.TxScopePayloadEncoding.Append(p.GetTxScope().GetPayloadEncoding())
	b.TxScopeCopyBasis.Append(p.GetTxScope().GetCopyBasis())

	buckets := p.GetBuckets()
	rx := newPQTrafficArrays(len(buckets))
	tx := newPQTrafficArrays(len(buckets))

	for i, bucket := range buckets {
		rx.set(i, bucket.GetRx())
		tx.set(i, bucket.GetTx())
	}

	b.BucketsRxPayloadBytes.Append(rx.payloadBytes)
	b.BucketsRxMessageCopies.Append(rx.messageCopies)
	b.BucketsRxMissing.Append(rx.missing)
	b.BucketsTxPayloadBytes.Append(tx.payloadBytes)
	b.BucketsTxMessageCopies.Append(tx.messageCopies)
	b.BucketsTxMissing.Append(tx.missing)

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
