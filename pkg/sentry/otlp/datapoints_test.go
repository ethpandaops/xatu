package otlp_test

import (
	"context"
	"net"
	"sync"
	"testing"

	chproto "github.com/ClickHouse/ch-go/proto"
	"github.com/prometheus/client_golang/prometheus"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/require"
	"go.opentelemetry.io/otel/attribute"
	"go.opentelemetry.io/otel/exporters/otlp/otlpmetric/otlpmetricgrpc"
	"go.opentelemetry.io/otel/exporters/otlp/otlpmetric/otlpmetrichttp"
	"go.opentelemetry.io/otel/metric"
	sdkmetric "go.opentelemetry.io/otel/sdk/metric"
	"go.opentelemetry.io/otel/sdk/metric/metricdata"
	"go.opentelemetry.io/otel/sdk/resource"
	collectormetrics "go.opentelemetry.io/proto/otlp/collector/metrics/v1"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	metricsv1 "go.opentelemetry.io/proto/otlp/metrics/v1"
	resourcev1 "go.opentelemetry.io/proto/otlp/resource/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	tabledefs "github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

const processID = "6f1c1f4e-3a4b-4c55-8d2e-7b9a0c1d2e3f"

type sink struct {
	mu     sync.Mutex
	events []*xatu.DecoratedEvent
}

func (s *sink) emit(_ context.Context, event *xatu.DecoratedEvent) otlp.Admission {
	s.mu.Lock()
	defer s.mu.Unlock()

	s.events = append(s.events, event)

	return otlp.AdmissionAdmitted
}

func freeAddr(t *testing.T) string {
	t.Helper()

	lis, err := net.Listen("tcp", "127.0.0.1:0")
	require.NoError(t, err)

	addr := lis.Addr().String()
	require.NoError(t, lis.Close())

	return addr
}

func startMetricsReceiver(t *testing.T) (grpcAddr, httpAddr string, s *sink) {
	t.Helper()

	grpcAddr, httpAddr, s = freeAddr(t), freeAddr(t), &sink{}

	metrics, err := otlp.NewMetrics("test", prometheus.NewRegistry())
	require.NoError(t, err)

	meta := func(context.Context) (*xatu.ClientMeta, error) {
		return &xatu.ClientMeta{Name: "test-sentry", Ethereum: &xatu.ClientMeta_Ethereum{Network: &xatu.ClientMeta_Ethereum_Network{Name: "devnet"}}}, nil
	}

	config := &otlp.Config{Enabled: true, GRPCAddr: grpcAddr, HTTPAddr: httpAddr, MetricNamePrefixes: []string{"eth.cl.gossip.", "test.allowed."}}

	receiver, err := otlp.NewReceiver(logrus.New(), config, meta, s.emit, metrics)
	require.NoError(t, err)
	require.NoError(t, receiver.Start(context.Background()))

	t.Cleanup(func() { _ = receiver.Stop(context.Background()) })

	return grpcAddr, httpAddr, s
}

func row(t *testing.T, event *xatu.DecoratedEvent) map[string]any {
	t.Helper()

	routes, err := tabledefs.All()
	require.NoError(t, err)

	for _, r := range routes {
		if r.EventNames()[0] != event.GetEvent().GetName() {
			continue
		}

		batch := r.NewBatch()
		require.NoError(t, batch.FlattenTo(event))

		for _, col := range batch.Input() {
			require.Equal(t, 1, col.Data.Rows(), col.Name)
		}

		snapper, ok := batch.(route.Snapshotter)
		require.True(t, ok)

		return snapper.Snapshot()[0]
	}

	t.Fatalf("no route for %s", event.GetEvent().GetName())

	return nil
}

func TestSDKMetricExportsBecomeRows(t *testing.T) {
	exporters := map[string]func(ctx context.Context, addr string) (sdkmetric.Exporter, error){
		"grpc": func(ctx context.Context, addr string) (sdkmetric.Exporter, error) {
			return otlpmetricgrpc.New(ctx, otlpmetricgrpc.WithEndpoint(addr), otlpmetricgrpc.WithInsecure(),
				otlpmetricgrpc.WithTemporalitySelector(func(sdkmetric.InstrumentKind) metricdata.Temporality { return metricdata.DeltaTemporality }))
		},
		"http": func(ctx context.Context, addr string) (sdkmetric.Exporter, error) {
			return otlpmetrichttp.New(ctx, otlpmetrichttp.WithEndpoint(addr), otlpmetrichttp.WithInsecure(),
				otlpmetrichttp.WithTemporalitySelector(func(sdkmetric.InstrumentKind) metricdata.Temporality { return metricdata.DeltaTemporality }))
		},
	}

	for protocol, newExporter := range exporters {
		t.Run(protocol, func(t *testing.T) {
			grpcAddr, httpAddr, s := startMetricsReceiver(t)

			addr := grpcAddr
			if protocol == "http" {
				addr = httpAddr
			}

			ctx := context.Background()
			exporter, err := newExporter(ctx, addr)
			require.NoError(t, err)

			provider := sdkmetric.NewMeterProvider(
				sdkmetric.WithReader(sdkmetric.NewPeriodicReader(exporter)),
				sdkmetric.WithResource(resource.NewSchemaless(
					attribute.String("service.name", "lighthouse-bn"),
					attribute.String("service.instance.id", processID),
					attribute.String("eth.node.id", "node-1"),
				)),
			)
			meter := provider.Meter("lighthouse.eth.telemetry")

			bytes, err := meter.Int64Counter("eth.cl.gossip.io", metric.WithUnit("By"))
			require.NoError(t, err)

			messages, err := meter.Int64Counter("eth.cl.gossip.messages", metric.WithUnit("{message}"))
			require.NoError(t, err)

			latency, err := meter.Float64Histogram("test.allowed.latency", metric.WithUnit("s"), metric.WithExplicitBucketBoundaries(0.1, 1))
			require.NoError(t, err)

			other, err := meter.Int64Counter("process.cpu.time")
			require.NoError(t, err)

			attestationRx := metric.WithAttributes(
				attribute.String("eth.cl.gossip.category", "attestation"),
				attribute.String("eth.cl.gossip.representation", "complete_payload"),
				attribute.String("network.io.direction", "receive"),
			)
			blockTx := metric.WithAttributes(
				attribute.String("eth.cl.gossip.category", "beacon_block"),
				attribute.String("eth.cl.gossip.representation", "complete_payload"),
				attribute.String("network.io.direction", "transmit"),
			)

			const bigBytes = 1<<52 + 7

			bytes.Add(ctx, bigBytes, attestationRx)
			bytes.Add(ctx, 0, blockTx)
			messages.Add(ctx, 3, attestationRx)
			latency.Record(ctx, 0.05)
			latency.Record(ctx, 2.5)
			other.Add(ctx, 1)

			require.NoError(t, provider.ForceFlush(ctx))
			require.NoError(t, provider.Shutdown(ctx))

			s.mu.Lock()
			defer s.mu.Unlock()

			rows := map[string]map[string]any{}

			for _, event := range s.events {
				r := row(t, event)
				attrs, ok := r["attributes"].(map[string]string)
				require.True(t, ok)

				name, ok := r["metric_name"].(string)
				require.True(t, ok)

				rows[name+"/"+attrs["eth.cl.gossip.category"]] = r
			}

			require.Len(t, rows, 4, "process.cpu.time is not allowlisted")

			io := rows["eth.cl.gossip.io/attestation"]
			require.Equal(t, float64(bigBytes), io["value"])
			require.Equal(t, "By", io["metric_unit"])
			require.Equal(t, "delta", io["aggregation_temporality"])
			require.Equal(t, true, io["is_monotonic"])
			require.Equal(t, processID, io["process_id"])
			require.Equal(t, "node-1", io["node_id"])
			require.Equal(t, "lighthouse-bn", io["service_name"])
			require.Equal(t, "lighthouse.eth.telemetry", io["scope_name"])
			require.Equal(t, "devnet", io["meta_network_name"])
			require.Equal(t, map[string]string{
				"eth.cl.gossip.category":       "attestation",
				"eth.cl.gossip.representation": "complete_payload",
				"network.io.direction":         "receive",
			}, io["attributes"])
			require.Less(t, io["start_date_time"], io["event_date_time"])

			require.Equal(t, float64(0), rows["eth.cl.gossip.io/beacon_block"]["value"])
			require.Equal(t, float64(3), rows["eth.cl.gossip.messages/attestation"]["value"])
			require.Equal(t, "{message}", rows["eth.cl.gossip.messages/attestation"]["metric_unit"])

			hist := rows["test.allowed.latency/"]
			require.Equal(t, uint64(2), hist["count"])
			require.Equal(t, 2.55, hist["sum"])
			require.Equal(t, []uint64{1, 0, 1}, hist["bucket_counts"])
			require.Equal(t, []float64{0.1, 1}, hist["explicit_bounds"])
		})
	}
}

func TestCumulativeSumsKeepEachExport(t *testing.T) {
	grpcAddr, _, s := startMetricsReceiver(t)
	ctx := context.Background()

	exporter, err := otlpmetricgrpc.New(ctx, otlpmetricgrpc.WithEndpoint(grpcAddr), otlpmetricgrpc.WithInsecure())
	require.NoError(t, err)

	provider := sdkmetric.NewMeterProvider(
		sdkmetric.WithReader(sdkmetric.NewPeriodicReader(exporter)),
		sdkmetric.WithResource(resource.NewSchemaless(attribute.String("service.instance.id", processID))),
	)

	bytes, err := provider.Meter("lighthouse.eth.telemetry").Int64Counter("eth.cl.gossip.io", metric.WithUnit("By"))
	require.NoError(t, err)

	rx := metric.WithAttributes(attribute.String("network.io.direction", "receive"))

	bytes.Add(ctx, 1<<52, rx)
	require.NoError(t, provider.ForceFlush(ctx))

	bytes.Add(ctx, 9, rx)
	require.NoError(t, provider.ForceFlush(ctx))
	require.NoError(t, provider.Shutdown(ctx))

	s.mu.Lock()
	defer s.mu.Unlock()

	require.Len(t, s.events, 3, "two flushes and the final export on shutdown")

	first, second := row(t, s.events[0]), row(t, s.events[1])

	require.Equal(t, "cumulative", first["aggregation_temporality"])
	require.Equal(t, float64(1<<52), first["value"])
	require.Equal(t, float64(1<<52+9), second["value"])
	require.Equal(t, first["start_date_time"], second["start_date_time"])
	require.Less(t, first["event_date_time"], second["event_date_time"])
}

func TestAttributeOrderDoesNotChangeTheRow(t *testing.T) {
	grpcAddr, _, s := startMetricsReceiver(t)

	conn, err := grpc.NewClient(grpcAddr, grpc.WithTransportCredentials(insecure.NewCredentials()))
	require.NoError(t, err)

	t.Cleanup(func() { _ = conn.Close() })

	str := func(k, v string) *commonv1.KeyValue {
		return &commonv1.KeyValue{Key: k, Value: &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: v}}}
	}

	attrs := []*commonv1.KeyValue{
		str("network.io.direction", "receive"),
		str("eth.cl.gossip.category", "attestation"),
		str("eth.cl.gossip.representation", "complete_payload"),
	}

	for _, order := range [][]*commonv1.KeyValue{attrs, {attrs[2], attrs[0], attrs[1]}} {
		_, err := collectormetrics.NewMetricsServiceClient(conn).Export(context.Background(), &collectormetrics.ExportMetricsServiceRequest{
			ResourceMetrics: []*metricsv1.ResourceMetrics{{
				Resource: &resourcev1.Resource{Attributes: []*commonv1.KeyValue{str("service.instance.id", processID)}},
				ScopeMetrics: []*metricsv1.ScopeMetrics{{Metrics: []*metricsv1.Metric{{Name: "eth.cl.gossip.io", Data: &metricsv1.Metric_Sum{Sum: &metricsv1.Sum{
					AggregationTemporality: metricsv1.AggregationTemporality_AGGREGATION_TEMPORALITY_CUMULATIVE,
					DataPoints:             []*metricsv1.NumberDataPoint{{Attributes: order, StartTimeUnixNano: 1, TimeUnixNano: 2, Value: &metricsv1.NumberDataPoint_AsInt{AsInt: 5}}},
				}}}}}},
			}},
		})
		require.NoError(t, err)
	}

	s.mu.Lock()
	defer s.mu.Unlock()

	require.Len(t, s.events, 2)

	var keys [2][]string

	for i, event := range s.events {
		routes, err := tabledefs.All()
		require.NoError(t, err)

		for _, r := range routes {
			if r.EventNames()[0] != event.GetEvent().GetName() {
				continue
			}

			batch := r.NewBatch()
			require.NoError(t, batch.FlattenTo(event))

			for _, col := range batch.Input() {
				if col.Name != "attributes" {
					continue
				}

				m, ok := col.Data.(*chproto.ColMap[string, string])
				require.True(t, ok)

				for _, kv := range m.RowKV(0) {
					keys[i] = append(keys[i], kv.Key)
				}
			}
		}
	}

	require.Equal(t, []string{"eth.cl.gossip.category", "eth.cl.gossip.representation", "network.io.direction"}, keys[0])
	require.Equal(t, keys[0], keys[1])
}

func TestRejectedDataPoints(t *testing.T) {
	grpcAddr, _, s := startMetricsReceiver(t)

	conn, err := grpc.NewClient(grpcAddr, grpc.WithTransportCredentials(insecure.NewCredentials()))
	require.NoError(t, err)

	t.Cleanup(func() { _ = conn.Close() })

	str := func(k, v string) *commonv1.KeyValue {
		return &commonv1.KeyValue{Key: k, Value: &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: v}}}
	}
	sum := func(name string, value int64) *metricsv1.Metric {
		return &metricsv1.Metric{Name: name, Data: &metricsv1.Metric_Sum{Sum: &metricsv1.Sum{
			AggregationTemporality: metricsv1.AggregationTemporality_AGGREGATION_TEMPORALITY_DELTA,
			IsMonotonic:            true,
			DataPoints:             []*metricsv1.NumberDataPoint{{StartTimeUnixNano: 1, TimeUnixNano: 2, Value: &metricsv1.NumberDataPoint_AsInt{AsInt: value}}},
		}}}
	}
	resourceMetrics := func(attrs []*commonv1.KeyValue, metrics ...*metricsv1.Metric) *metricsv1.ResourceMetrics {
		return &metricsv1.ResourceMetrics{
			Resource:     &resourcev1.Resource{Attributes: attrs},
			ScopeMetrics: []*metricsv1.ScopeMetrics{{Metrics: metrics}},
		}
	}

	identified := []*commonv1.KeyValue{str("service.instance.id", processID)}

	resp, err := collectormetrics.NewMetricsServiceClient(conn).Export(context.Background(), &collectormetrics.ExportMetricsServiceRequest{
		ResourceMetrics: []*metricsv1.ResourceMetrics{
			resourceMetrics(identified,
				sum("eth.cl.gossip.io", 1<<53),
				sum("eth.cl.gossip.io", 1<<53+1),
				sum("other.metric", 1<<60),
				&metricsv1.Metric{Name: "eth.cl.gossip.sizes", Data: &metricsv1.Metric_ExponentialHistogram{ExponentialHistogram: &metricsv1.ExponentialHistogram{
					DataPoints: []*metricsv1.ExponentialHistogramDataPoint{{TimeUnixNano: 2}},
				}}},
			),
			resourceMetrics(nil, sum("eth.cl.gossip.io", 1)),
		},
	})
	require.NoError(t, err)
	require.Equal(t, int64(3), resp.GetPartialSuccess().GetRejectedDataPoints(), resp.GetPartialSuccess().GetErrorMessage())
	require.Contains(t, resp.GetPartialSuccess().GetErrorMessage(), "beyond the exact Float64 range")

	s.mu.Lock()
	defer s.mu.Unlock()

	require.Len(t, s.events, 1)
	require.Equal(t, int64(1<<53), s.events[0].GetOtelMetricsSum().GetAsInt())
}
