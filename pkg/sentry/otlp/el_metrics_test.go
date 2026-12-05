package otlp_test

import (
	"bytes"
	"context"
	"net"
	"net/http"
	"sync"
	"testing"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/sirupsen/logrus"
	colmetricspb "go.opentelemetry.io/proto/otlp/collector/metrics/v1"
	commonpb "go.opentelemetry.io/proto/otlp/common/v1"
	metricspb "go.opentelemetry.io/proto/otlp/metrics/v1"
	resourcepb "go.opentelemetry.io/proto/otlp/resource/v1"
	"google.golang.org/protobuf/proto"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

func kvStr(k, v string) *commonpb.KeyValue {
	return &commonpb.KeyValue{
		Key:   k,
		Value: &commonpb.AnyValue{Value: &commonpb.AnyValue_StringValue{StringValue: v}},
	}
}

func TestELFrameMetricsIngestionViaPrefix(t *testing.T) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("listen: %v", err)
	}
	httpAddr := ln.Addr().String()
	_ = ln.Close()

	reg := prometheus.NewRegistry()
	metrics, err := otlp.NewMetrics("test_el_metrics", reg)
	if err != nil {
		t.Fatalf("NewMetrics: %v", err)
	}

	var mu sync.Mutex
	counts := map[string]int{}

	cfg := &otlp.Config{
		Enabled:            true,
		HTTPAddr:           httpAddr,
		MetricNamePrefixes: []string{"eth.el."},
	}
	clientMeta := func(ctx context.Context) (*xatu.ClientMeta, error) {
		return &xatu.ClientMeta{Name: "el-metrics-test-sentry"}, nil
	}
	admit := func(ctx context.Context, ev *xatu.DecoratedEvent) otlp.Admission {
		mu.Lock()
		counts[ev.GetEvent().GetName().String()]++
		mu.Unlock()
		return otlp.AdmissionAdmitted
	}

	log := logrus.New()
	log.SetLevel(logrus.WarnLevel)
	recv, err := otlp.NewReceiver(log, cfg, clientMeta, admit, metrics)
	if err != nil {
		t.Fatalf("NewReceiver: %v", err)
	}

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	if err := recv.Start(ctx); err != nil {
		t.Fatalf("Start: %v", err)
	}
	defer func() { _ = recv.Stop(context.Background()) }()

	const startNS uint64 = 1_800_000_000_000_000_000
	const endNS uint64 = startNS + 100_000_000

	durationBounds := []float64{
		0.0000005, 0.000001, 0.0000025, 0.000005, 0.00001, 0.000025, 0.00005, 0.0001,
		0.00015, 0.00025, 0.0005, 0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1,
		0.25, 0.5, 1.0, 2.5, 10.0,
	}
	prefixGasBounds := []float64{
		25000, 50000, 75000, 100000, 150000, 200000, 250000, 300000,
		400000, 500000, 750000, 1000000, 2000000, 16777216,
	}

	histMetric := func(name, unit string, bounds []float64, attrs ...*commonpb.KeyValue) *metricspb.Metric {
		buckets := make([]uint64, len(bounds)+1)
		buckets[0] = 1
		sum := bounds[0]
		return &metricspb.Metric{
			Name: name,
			Unit: unit,
			Data: &metricspb.Metric_Histogram{
				Histogram: &metricspb.Histogram{
					AggregationTemporality: metricspb.AggregationTemporality_AGGREGATION_TEMPORALITY_CUMULATIVE,
					DataPoints: []*metricspb.HistogramDataPoint{
						{
							StartTimeUnixNano: startNS,
							TimeUnixNano:      endNS,
							Count:             1,
							Sum:               &sum,
							ExplicitBounds:    bounds,
							BucketCounts:      buckets,
							Attributes:        attrs,
						},
					},
				},
			},
		}
	}

	req := &colmetricspb.ExportMetricsServiceRequest{
		ResourceMetrics: []*metricspb.ResourceMetrics{
			{
				Resource: &resourcepb.Resource{
					Attributes: []*commonpb.KeyValue{
						kvStr("eth.node.id", "reth-bogota-1"),
						kvStr("service.name", "reth-el"),
						kvStr("service.instance.id", "550e8400-e29b-41d4-a716-446655440000"),
					},
				},
				ScopeMetrics: []*metricspb.ScopeMetrics{
					{
						Scope: &commonpb.InstrumentationScope{Name: "eth.telemetry.el", Version: "0.13.0"},
						Metrics: []*metricspb.Metric{
							histMetric("eth.el.frame.duration", "s", durationBounds,
								kvStr("eth.el.path", "block_exec"),
								kvStr("eth.el.frame.mode", "proof"),
								kvStr("eth.el.frame.role", "proof"),
								kvStr("eth.el.frame.eval_path", "native_verifier"),
								kvStr("eth.el.frame.status", "success"),
							),
							histMetric("eth.el.verify.duration", "s", durationBounds,
								kvStr("eth.el.path", "block_exec"),
								kvStr("eth.el.verify.scheme", "leansphincs"),
								kvStr("eth.el.verify.source", "computed"),
								kvStr("eth.el.outcome", "valid"),
							),
							histMetric("eth.el.tx.duration", "s", durationBounds,
								kvStr("eth.el.path", "block_exec"),
								kvStr("eth.el.tx.type", "frame_0x06"),
								kvStr("eth.el.outcome", "valid"),
							),
							histMetric("eth.el.validation_prefix.gas", "{gas}", prefixGasBounds,
								kvStr("eth.el.path", "block_exec"),
								kvStr("eth.el.outcome", "valid"),
							),
							{
								Name: "eth.el.gas.processed",
								Unit: "{gas}",
								Data: &metricspb.Metric_Sum{
									Sum: &metricspb.Sum{
										IsMonotonic:            true,
										AggregationTemporality: metricspb.AggregationTemporality_AGGREGATION_TEMPORALITY_CUMULATIVE,
										DataPoints: []*metricspb.NumberDataPoint{
											{
												StartTimeUnixNano: startNS,
												TimeUnixNano:      endNS,
												Value:             &metricspb.NumberDataPoint_AsDouble{AsDouble: 45000},
												Attributes: []*commonpb.KeyValue{
													kvStr("eth.el.path", "block_exec"),
													kvStr("eth.el.tx.type", "frame_0x06"),
													kvStr("eth.el.gas.dimension", "execution"),
													kvStr("eth.el.frame.mode", "verify"),
												},
											},
										},
									},
								},
							},
						},
					},
				},
			},
		},
	}

	raw, err := proto.Marshal(req)
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}

	resp, err := http.Post("http://"+httpAddr+"/v1/metrics", "application/x-protobuf", bytes.NewReader(raw))
	if err != nil {
		t.Fatalf("post: %v", err)
	}
	defer resp.Body.Close()

	if resp.StatusCode != http.StatusOK {
		t.Fatalf("unexpected HTTP status %d", resp.StatusCode)
	}

	var out colmetricspb.ExportMetricsServiceResponse
	var respBuf bytes.Buffer
	_, _ = respBuf.ReadFrom(resp.Body)
	if err := proto.Unmarshal(respBuf.Bytes(), &out); err != nil {
		t.Fatalf("unmarshal response: %v", err)
	}
	if out.PartialSuccess != nil && out.PartialSuccess.RejectedDataPoints != 0 {
		t.Fatalf("unexpected rejected data points: %d (%s)", out.PartialSuccess.RejectedDataPoints, out.PartialSuccess.ErrorMessage)
	}

	mu.Lock()
	defer mu.Unlock()
	if counts["OTEL_METRICS_HISTOGRAM"] != 4 {
		t.Fatalf("expected 4 OTEL_METRICS_HISTOGRAM events, got %+v", counts)
	}
	if counts["OTEL_METRICS_SUM"] != 1 {
		t.Fatalf("expected 1 OTEL_METRICS_SUM event, got %+v", counts)
	}
}
