package otel

import (
	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/metrics"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelMetricsSumTableName, xatu.Event_OTEL_METRICS_SUM, func() route.ColumnarBatch { return newotelMetricsSumBatch() })
}

func (b *otelMetricsSumBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelMetricsSum()
	if err := validateMetric(event, p.GetMetric()); err != nil {
		return err
	}

	appendMetric(p.GetMetric(), &b.UpdatedDateTime, &b.EventDateTime, &b.StartDateTime, &b.NodeID, &b.ServiceName, &b.ProcessID, &b.ScopeName, &b.MetricName, &b.MetricUnit, b.Attributes)

	if v, ok := p.GetValue().(*metrics.Sum_AsInt); ok {
		b.Value.Append(float64(v.AsInt))
		b.ValueInt.Append(chproto.NewNullable(v.AsInt))
	} else {
		b.Value.Append(p.GetAsDouble())
		b.ValueInt.Append(chproto.Nullable[int64]{})
	}

	b.AggregationTemporality.Append(p.GetAggregationTemporality())
	b.IsMonotonic.Append(p.GetIsMonotonic())
	b.Flags.Append(p.GetMetric().GetFlags())

	b.appendMetadata(event)
	b.rows++

	return nil
}
