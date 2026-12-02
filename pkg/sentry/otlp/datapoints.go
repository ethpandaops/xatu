package otlp

import (
	"context"
	"errors"
	"fmt"
	"math"
	"strconv"
	"strings"
	"time"

	collectormetrics "go.opentelemetry.io/proto/otlp/collector/metrics/v1"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	metricsv1 "go.opentelemetry.io/proto/otlp/metrics/v1"
	resourcev1 "go.opentelemetry.io/proto/otlp/resource/v1"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry/metrics"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const maxExactFloatInteger = 1 << 53

type metricsService struct {
	collectormetrics.UnimplementedMetricsServiceServer

	r *Receiver
}

// Export implements the OTLP MetricsService.
func (s metricsService) Export(ctx context.Context, req *collectormetrics.ExportMetricsServiceRequest) (*collectormetrics.ExportMetricsServiceResponse, error) {
	resp, err := s.r.exportMetrics(ctx, req)
	if err != nil {
		return nil, status.Error(codes.Unavailable, err.Error())
	}

	return resp, nil
}

func (r *Receiver) metricAllowed(name string) bool {
	for _, prefix := range r.config.MetricNamePrefixes {
		if strings.HasPrefix(name, prefix) {
			return true
		}
	}

	return false
}

func (r *Receiver) exportMetrics(ctx context.Context, req *collectormetrics.ExportMetricsServiceRequest) (*collectormetrics.ExportMetricsServiceResponse, error) {
	var (
		pending    []pendingEvent
		notAllowed int
	)

	for _, resourceMetrics := range req.GetResourceMetrics() {
		resource := resourceIdentity(resourceMetrics.GetResource())

		for _, scopeMetrics := range resourceMetrics.GetScopeMetrics() {
			scope := scopeMetrics.GetScope().GetName()

			for _, metric := range scopeMetrics.GetMetrics() {
				points := dataPointCount(metric)
				if !r.metricAllowed(metric.GetName()) {
					notAllowed += points

					continue
				}

				for i := range points {
					pending = append(pending, pendingEvent{label: metric.GetName(), convert: func(meta *xatu.ClientMeta) (*xatu.DecoratedEvent, error) {
						return dataPointEvent(meta, resource, scope, metric, i)
					}})
				}
			}
		}
	}

	r.metrics.addNotAllowedPoints(notAllowed)

	rejected, message, err := r.admit(ctx, pending, r.metrics.addPoint)
	if err != nil {
		return nil, err
	}

	resp := &collectormetrics.ExportMetricsServiceResponse{}
	if rejected > 0 {
		resp.PartialSuccess = &collectormetrics.ExportMetricsPartialSuccess{RejectedDataPoints: rejected, ErrorMessage: message}
	}

	return resp, nil
}

func resourceIdentity(resource *resourcev1.Resource) *metrics.Metric {
	m := &metrics.Metric{}

	for _, kv := range resource.GetAttributes() {
		switch kv.GetKey() {
		case AttributeNodeID:
			m.NodeId = kv.GetValue().GetStringValue()
		case AttributeServiceName:
			m.ServiceName = kv.GetValue().GetStringValue()
		case AttributeProcessID:
			m.ProcessId = kv.GetValue().GetStringValue()
		}
	}

	return m
}

func dataPointCount(m *metricsv1.Metric) int {
	switch data := m.GetData().(type) {
	case *metricsv1.Metric_Sum:
		return len(data.Sum.GetDataPoints())
	case *metricsv1.Metric_Gauge:
		return len(data.Gauge.GetDataPoints())
	case *metricsv1.Metric_Histogram:
		return len(data.Histogram.GetDataPoints())
	case *metricsv1.Metric_ExponentialHistogram:
		return len(data.ExponentialHistogram.GetDataPoints())
	case *metricsv1.Metric_Summary:
		return len(data.Summary.GetDataPoints())
	default:
		return 0
	}
}

func dataPointEvent(meta *xatu.ClientMeta, resource *metrics.Metric, scope string, m *metricsv1.Metric, i int) (*xatu.DecoratedEvent, error) {
	if resource.GetProcessId() == "" {
		return nil, errors.New("resource has no " + AttributeProcessID)
	}

	identity := func(p interface {
		GetAttributes() []*commonv1.KeyValue
		GetStartTimeUnixNano() uint64
		GetTimeUnixNano() uint64
		GetFlags() uint32
	}) (*metrics.Metric, error) {
		attrs, err := attributeStrings(p.GetAttributes())
		if err != nil {
			return nil, err
		}

		if p.GetTimeUnixNano() == 0 || p.GetTimeUnixNano() > math.MaxInt64 || p.GetStartTimeUnixNano() > p.GetTimeUnixNano() {
			return nil, errors.New("time is missing, out of range or before the start time")
		}

		return &metrics.Metric{
			NodeId:          resource.GetNodeId(),
			ServiceName:     resource.GetServiceName(),
			ProcessId:       resource.GetProcessId(),
			ScopeName:       scope,
			Name:            m.GetName(),
			Unit:            m.GetUnit(),
			Attributes:      attrs,
			StartTimeUnixNs: wrapperspb.UInt64(p.GetStartTimeUnixNano()),
			TimeUnixNs:      wrapperspb.UInt64(p.GetTimeUnixNano()),
			Flags:           p.GetFlags(),
		}, nil
	}

	var (
		name   xatu.Event_Name
		metric *metrics.Metric
		set    func(e *xatu.DecoratedEvent)
		err    error
	)

	switch d := m.GetData().(type) {
	case *metricsv1.Metric_Sum:
		p := d.Sum.GetDataPoints()[i]
		sum := &metrics.Sum{IsMonotonic: d.Sum.GetIsMonotonic()}

		if sum.Metric, err = identity(p); err == nil {
			sum.AggregationTemporality, err = temporality(d.Sum.GetAggregationTemporality())
		}

		if err == nil {
			var asInt bool

			if asInt, err = numberValue(p); asInt {
				sum.Value = &metrics.Sum_AsInt{AsInt: p.GetAsInt()}
			} else {
				sum.Value = &metrics.Sum_AsDouble{AsDouble: p.GetAsDouble()}
			}
		}

		name, metric = xatu.Event_OTEL_METRICS_SUM, sum.GetMetric()
		set = func(e *xatu.DecoratedEvent) { e.Data = &xatu.DecoratedEvent_OtelMetricsSum{OtelMetricsSum: sum} }
	case *metricsv1.Metric_Gauge:
		p := d.Gauge.GetDataPoints()[i]
		gauge := &metrics.Gauge{}

		if gauge.Metric, err = identity(p); err == nil {
			var asInt bool

			if asInt, err = numberValue(p); asInt {
				gauge.Value = &metrics.Gauge_AsInt{AsInt: p.GetAsInt()}
			} else {
				gauge.Value = &metrics.Gauge_AsDouble{AsDouble: p.GetAsDouble()}
			}
		}

		name, metric = xatu.Event_OTEL_METRICS_GAUGE, gauge.GetMetric()
		set = func(e *xatu.DecoratedEvent) { e.Data = &xatu.DecoratedEvent_OtelMetricsGauge{OtelMetricsGauge: gauge} }
	case *metricsv1.Metric_Histogram:
		p := d.Histogram.GetDataPoints()[i]
		histogram := &metrics.Histogram{
			Count:          p.GetCount(),
			BucketCounts:   p.GetBucketCounts(),
			ExplicitBounds: p.GetExplicitBounds(),
		}

		if p.Sum != nil {
			histogram.Sum = wrapperspb.Double(p.GetSum())
		}

		if p.Min != nil {
			histogram.Min = wrapperspb.Double(p.GetMin())
		}

		if p.Max != nil {
			histogram.Max = wrapperspb.Double(p.GetMax())
		}

		if histogram.Metric, err = identity(p); err == nil {
			histogram.AggregationTemporality, err = temporality(d.Histogram.GetAggregationTemporality())
		}

		if err == nil && len(p.GetBucketCounts()) != 0 && len(p.GetBucketCounts()) != len(p.GetExplicitBounds())+1 {
			err = fmt.Errorf("%d bucket counts for %d bounds", len(p.GetBucketCounts()), len(p.GetExplicitBounds()))
		}

		name, metric = xatu.Event_OTEL_METRICS_HISTOGRAM, histogram.GetMetric()
		set = func(e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelMetricsHistogram{OtelMetricsHistogram: histogram}
		}
	default:
		return nil, fmt.Errorf("%T data points are not supported", m.GetData())
	}

	if err != nil {
		return nil, err
	}

	event, err := newEvent(meta, time.Unix(0, int64(metric.GetTimeUnixNs().GetValue())).UTC()) //nolint:gosec // identity bounds it to int64
	if err != nil {
		return nil, err
	}

	event.Event.Name = name
	set(event)

	return event, nil
}

func numberValue(p *metricsv1.NumberDataPoint) (asInt bool, err error) {
	switch v := p.GetValue().(type) {
	case *metricsv1.NumberDataPoint_AsInt:
		if v.AsInt > maxExactFloatInteger || v.AsInt < -maxExactFloatInteger {
			return true, fmt.Errorf("integer %d is beyond the exact Float64 range", v.AsInt)
		}

		return true, nil
	case *metricsv1.NumberDataPoint_AsDouble:
		return false, nil
	default:
		if p.GetFlags()&uint32(metricsv1.DataPointFlags_DATA_POINT_FLAGS_NO_RECORDED_VALUE_MASK) != 0 {
			return false, nil
		}

		return false, errors.New("data point has no value")
	}
}

func temporality(t metricsv1.AggregationTemporality) (string, error) {
	switch t {
	case metricsv1.AggregationTemporality_AGGREGATION_TEMPORALITY_DELTA:
		return "delta", nil
	case metricsv1.AggregationTemporality_AGGREGATION_TEMPORALITY_CUMULATIVE:
		return "cumulative", nil
	default:
		return "", errors.New("aggregation temporality is unspecified")
	}
}

func attributeStrings(kvs []*commonv1.KeyValue) (map[string]string, error) {
	attrs := make(map[string]string, len(kvs))

	for _, kv := range kvs {
		if _, ok := attrs[kv.GetKey()]; ok {
			return nil, fmt.Errorf("duplicate attribute %s", kv.GetKey())
		}

		switch v := kv.GetValue().GetValue().(type) {
		case *commonv1.AnyValue_StringValue:
			attrs[kv.GetKey()] = v.StringValue
		case *commonv1.AnyValue_IntValue:
			attrs[kv.GetKey()] = strconv.FormatInt(v.IntValue, 10)
		case *commonv1.AnyValue_DoubleValue:
			attrs[kv.GetKey()] = strconv.FormatFloat(v.DoubleValue, 'g', -1, 64)
		case *commonv1.AnyValue_BoolValue:
			attrs[kv.GetKey()] = strconv.FormatBool(v.BoolValue)
		default:
			return nil, fmt.Errorf("attribute %s is not a string, integer, double or boolean", kv.GetKey())
		}
	}

	return attrs, nil
}
