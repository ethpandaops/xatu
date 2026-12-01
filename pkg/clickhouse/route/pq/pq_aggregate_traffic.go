package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqAggregateTrafficTableName, xatu.Event_PQ_AGGREGATE_TRAFFIC, func() route.ColumnarBatch { return newpqAggregateTrafficBatch() })
}

func (b *pqAggregateTrafficBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqAggregateTraffic()
	if err := validate(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	appendEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.Topic.Append(p.GetTopic())
	appendTime(p.GetWindowStart(), &b.WindowStartDateTime, &b.WindowStartMonoNs, &b.WindowStartProcessID)
	b.BucketNs.Append(p.GetBucketNs().GetValue())
	b.RxScopeCodeLocation.Append(p.GetRxScope().GetCodeLocation())
	b.RxScopePayloadEncoding.Append(p.GetRxScope().GetPayloadEncoding())
	b.RxScopeCopyBasis.Append(p.GetRxScope().GetCopyBasis())
	b.TxScopeCodeLocation.Append(p.GetTxScope().GetCodeLocation())
	b.TxScopePayloadEncoding.Append(p.GetTxScope().GetPayloadEncoding())
	b.TxScopeCopyBasis.Append(p.GetTxScope().GetCopyBasis())

	buckets := p.GetBuckets()
	rx := newTrafficArrays(len(buckets))
	tx := newTrafficArrays(len(buckets))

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

	b.appendMetadata(event)
	b.rows++

	return nil
}
