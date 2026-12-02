package otel

import (
	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelMetricsHistogramTableName, xatu.Event_OTEL_METRICS_HISTOGRAM, func() route.ColumnarBatch { return newotelMetricsHistogramBatch() })
}

func (b *otelMetricsHistogramBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelMetricsHistogram()
	if err := validateMetric(event, p.GetMetric()); err != nil {
		return err
	}

	appendMetric(p.GetMetric(), &b.UpdatedDateTime, &b.EventDateTime, &b.StartDateTime, &b.NodeID, &b.ServiceName, &b.ProcessID, &b.ScopeName, &b.MetricName, &b.MetricUnit, b.Attributes)
	b.Count.Append(p.GetCount())
	b.Sum.Append(nullDouble(p.GetSum()))
	b.Min.Append(nullDouble(p.GetMin()))
	b.Max.Append(nullDouble(p.GetMax()))
	b.BucketCounts.Append(append([]uint64{}, p.GetBucketCounts()...))
	b.ExplicitBounds.Append(append([]float64{}, p.GetExplicitBounds()...))
	b.AggregationTemporality.Append(p.GetAggregationTemporality())
	b.Flags.Append(p.GetMetric().GetFlags())

	b.appendMetadata(event)
	b.rows++

	return nil
}
