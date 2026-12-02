package otel

import (
	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/metrics"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelMetricsGaugeTableName, xatu.Event_OTEL_METRICS_GAUGE, func() route.ColumnarBatch { return newotelMetricsGaugeBatch() })
}

func (b *otelMetricsGaugeBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelMetricsGauge()
	if err := validateMetric(event, p.GetMetric()); err != nil {
		return err
	}

	appendMetric(p.GetMetric(), &b.UpdatedDateTime, &b.EventDateTime, &b.StartDateTime, &b.NodeID, &b.ServiceName, &b.ProcessID, &b.ScopeName, &b.MetricName, &b.MetricUnit, b.Attributes)

	if v, ok := p.GetValue().(*metrics.Gauge_AsInt); ok {
		b.Value.Append(float64(v.AsInt))
	} else {
		b.Value.Append(p.GetAsDouble())
	}

	b.Flags.Append(p.GetMetric().GetFlags())

	b.appendMetadata(event)
	b.rows++

	return nil
}
