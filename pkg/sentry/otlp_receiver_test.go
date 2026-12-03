package sentry

import (
	"context"
	"errors"
	"net"
	"strconv"
	"testing"
	"time"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
	collectorlogs "go.opentelemetry.io/proto/otlp/collector/logs/v1"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	logsv1 "go.opentelemetry.io/proto/otlp/logs/v1"
	resourcev1 "go.opentelemetry.io/proto/otlp/resource/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"

	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/output"
	xatuoutput "github.com/ethpandaops/xatu/pkg/output/xatu"
	"github.com/ethpandaops/xatu/pkg/processor"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

const (
	admissionTestEvent = "pq.admission_test"
	admittedResult     = "admitted"
	admissionRefusal   = "admission_rejected"
	processorDropped   = "items_dropped_total"
)

func TestOTLPRealOutputQueue(t *testing.T) {
	ctx := context.Background()
	sink := newOTLPTestSink(t, "capacity_one", "127.0.0.1:1", processor.ShippingMethodAsync, false)
	s := newOTLPTestSentry(sink)
	receiver, registry := newOTLPTestReceiver(t, s.admitOTLPEvent, readyOTLPTestMeta)
	initialDrops := processorMetricValue(t, sink, processorDropped)

	// With no running worker, the first record fills the only slot.
	response, err := receiver.Export(ctx, pqAdmissionRequest(2))
	require.NoError(t, err, "a retryable error would replay the admitted prefix")
	require.EqualValues(t, 1, response.GetPartialSuccess().GetRejectedLogRecords())
	assert.Equal(t, 1.0, otlpResultValue(t, registry, admittedResult))
	assert.Equal(t, 1.0, otlpResultValue(t, registry, admissionRefusal))
	assert.Equal(t, initialDrops+1, processorMetricValue(t, sink, processorDropped))

	// A new request against the still-full queue has no side effects.
	response, err = receiver.Export(ctx, pqAdmissionRequest(2))
	assert.Equal(t, codes.Unavailable, status.Code(err))
	assert.Nil(t, response)
	assert.Equal(t, 1.0, otlpResultValue(t, registry, admittedResult))
	assert.Equal(t, 3.0, otlpResultValue(t, registry, admissionRefusal))
	assert.Equal(t, initialDrops+3, processorMetricValue(t, sink, processorDropped))

	require.NoError(t, sink.Stop(ctx))
	_, err = receiver.Export(ctx, pqAdmissionRequest(1))
	assert.Equal(t, codes.Unavailable, status.Code(err))
	assert.Equal(t, 4.0, otlpResultValue(t, registry, admissionRefusal))
	assert.Equal(t, initialDrops+3, processorMetricValue(t, sink, processorDropped), "shutdown has its own processor path")
}

func TestOTLPRequiredOutputs(t *testing.T) {
	const (
		ready    = "ready"
		full     = "full"
		filtered = "filtered"
		opaque   = "opaque"
	)

	cases := []struct {
		name    string
		outputs []string
		want    otlp.Admission
	}{
		{name: "two_admissions", outputs: []string{ready, ready}, want: otlp.AdmissionAdmitted},
		{name: "all_filtered", outputs: []string{filtered, filtered}, want: otlp.AdmissionFiltered},
		{name: "filter_and_admission", outputs: []string{filtered, ready}, want: otlp.AdmissionAdmitted},
		{name: "admission_then_full", outputs: []string{ready, full}, want: otlp.AdmissionIncomplete},
		{name: "full_then_admission", outputs: []string{full, ready}, want: otlp.AdmissionIncomplete},
		{name: "filter_and_full", outputs: []string{filtered, full}, want: otlp.AdmissionUnavailable},
		{name: "two_full", outputs: []string{full, full}, want: otlp.AdmissionUnavailable},
		{name: "legacy_and_full", outputs: []string{opaque, full}, want: otlp.AdmissionIncomplete},
		{name: "legacy_and_admission", outputs: []string{opaque, ready}, want: otlp.AdmissionUnknown},
		{name: "no_outputs", want: otlp.AdmissionUnknown},
	}
	ctx := context.Background()
	event := pqAdmissionEvent()

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			sinks := make([]output.Sink, 0, len(tc.outputs))
			for i, state := range tc.outputs {
				if state == opaque {
					sinks = append(sinks, &opaqueOTLPTestSink{})

					continue
				}

				sink := newOTLPTestSink(t, tc.name+strconv.Itoa(i), "127.0.0.1:1", processor.ShippingMethodAsync, state == filtered)
				if state == full {
					require.NoError(t, sink.HandleNewDecoratedEvent(ctx, event))
				}

				sinks = append(sinks, sink)
			}

			assert.Equal(t, tc.want, newOTLPTestSentry(sinks...).admitOTLPEvent(ctx, event))
		})
	}
}

func TestOTLPSyncTimeoutAfterEnqueueIsUnknown(t *testing.T) {
	sink := newOTLPTestSink(t, "sync_timeout", "127.0.0.1:1", processor.ShippingMethodSync, false)

	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()

	outcome, err := sink.AdmitDecoratedEvent(ctx, pqAdmissionEvent())
	assert.Equal(t, xatuoutput.AdmissionUnknown, outcome)
	require.ErrorIs(t, err, context.DeadlineExceeded)
	// The timeout occurred waiting for completion after the single slot was filled.
	require.ErrorIs(t, sink.HandleNewDecoratedEvent(context.Background(), pqAdmissionEvent()), processor.ErrQueueFull)
}

func TestOTLPCancellationAfterAdmission(t *testing.T) {
	sink := newOTLPTestSink(t, "cancel_after_admission", "127.0.0.1:1", processor.ShippingMethodAsync, false)
	s := newOTLPTestSentry(sink)

	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	receiver, registry := newOTLPTestReceiver(t, func(ctx context.Context, event *xatu.DecoratedEvent) otlp.Admission {
		outcome := s.admitOTLPEvent(ctx, event)

		cancel()

		return outcome
	}, readyOTLPTestMeta)
	response, err := receiver.Export(ctx, pqAdmissionRequest(3))
	require.NoError(t, err)
	require.EqualValues(t, 2, response.GetPartialSuccess().GetRejectedLogRecords())
	assert.Equal(t, 1.0, otlpResultValue(t, registry, admittedResult))
	assert.Equal(t, 2.0, otlpResultValue(t, registry, "cancelled"))
	assert.Zero(t, processorMetricValue(t, sink, processorDropped), "canceled records never reached the full queue")

	response, err = receiver.Export(ctx, pqAdmissionRequest(1))
	assert.Nil(t, response)
	assert.Equal(t, codes.Unavailable, status.Code(err))
	assert.Equal(t, 1.0, otlpResultValue(t, registry, admittedResult))
	assert.Equal(t, 3.0, otlpResultValue(t, registry, "cancelled"))
}

func TestOTLPMissingClientMetadataPreventsAdmission(t *testing.T) {
	receiver, registry := newOTLPTestReceiver(t, func(context.Context, *xatu.DecoratedEvent) otlp.Admission {
		t.Error("dispatched record without metadata")

		return otlp.AdmissionUnknown
	}, func(context.Context) (*xatu.ClientMeta, error) {
		return nil, nil //nolint:nilnil // Exercise malformed metadata from an otherwise successful callback.
	})
	response, err := receiver.Export(context.Background(), pqAdmissionRequest(1))

	assert.Equal(t, codes.Unavailable, status.Code(err))
	assert.Nil(t, response)
	assert.Equal(t, 1.0, otlpResultValue(t, registry, "unavailable"))
}

func TestOTLPAsyncAdmissionPrecedesUpstreamFailure(t *testing.T) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	require.NoError(t, err)

	server := grpc.NewServer()
	t.Cleanup(server.Stop)

	upstream := &failingOTLPTestIngester{release: make(chan struct{})}

	xatu.RegisterEventIngesterServer(server, upstream)
	go func() { _ = server.Serve(listener) }()

	sink := newOTLPTestSink(t, "async_failure", listener.Addr().String(), processor.ShippingMethodAsync, false)
	initialFailures := processorMetricValue(t, sink, "items_failed_total")
	ctx := context.Background()
	require.NoError(t, sink.Start(ctx))
	receiver, registry := newOTLPTestReceiver(t, newOTLPTestSentry(sink).admitOTLPEvent, readyOTLPTestMeta)

	response, err := receiver.Export(ctx, pqAdmissionRequest(1))

	close(upstream.release)
	require.NoError(t, err)
	assert.Nil(t, response.GetPartialSuccess())
	require.Eventually(t, func() bool {
		return processorMetricValue(t, sink, "items_failed_total") == initialFailures+1
	}, 2*time.Second, 10*time.Millisecond)
	assert.Equal(t, 1.0, otlpResultValue(t, registry, admittedResult))
}

type opaqueOTLPTestSink struct {
	output.Sink
}

func (*opaqueOTLPTestSink) Type() string { return "opaque_test" }

func (*opaqueOTLPTestSink) HandleNewDecoratedEvent(context.Context, *xatu.DecoratedEvent) error {
	return errors.New("possibly failed after accepting the event")
}

type failingOTLPTestIngester struct {
	xatu.UnimplementedEventIngesterServer
	release chan struct{}
}

func (s *failingOTLPTestIngester) CreateEvents(ctx context.Context, _ *xatu.CreateEventsRequest) (*xatu.CreateEventsResponse, error) {
	select {
	case <-s.release:
		return nil, status.Error(codes.Internal, "synthetic upstream failure")
	case <-ctx.Done():
		return nil, ctx.Err()
	}
}

func readyOTLPTestMeta(context.Context) (*xatu.ClientMeta, error) {
	return &xatu.ClientMeta{}, nil
}

func newOTLPTestSink(t *testing.T, name, address string, shipping processor.ShippingMethod, filtered bool) *xatuoutput.Xatu {
	t.Helper()

	filter := &xatu.EventFilterConfig{}
	if filtered {
		filter.ExcludeEventNames = []string{xatu.Event_OTEL_PQ_CONTEXT.String()}
	}

	sink, err := xatuoutput.New(name, &xatuoutput.Config{
		Address: address, MaxQueueSize: 1, MaxExportBatchSize: 1, Workers: 1,
		BatchTimeout: time.Second, ExportTimeout: time.Second,
	}, logrus.New(), filter, shipping)
	require.NoError(t, err)
	t.Cleanup(func() {
		ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
		defer cancel()

		require.NoError(t, sink.Stop(ctx))
	})

	return sink
}

func newOTLPTestSentry(sinks ...output.Sink) *Sentry {
	return &Sentry{
		log:          logrus.New(),
		sinks:        sinks,
		sinkSuppress: observability.NewSuppressors(len(sinks), time.Second),
		metrics: &Metrics{decoratedEventTotal: prometheus.NewCounterVec(prometheus.CounterOpts{
			Name: "test_decorated_event_total",
			Help: "Decorated records dispatched in an admission test.",
		}, []string{"type", "network_id"})},
		summary: &Summary{},
	}
}

func newOTLPTestReceiver(t *testing.T, emit otlp.EmitFunc, meta otlp.MetaFunc) (*otlp.Receiver, *prometheus.Registry) {
	t.Helper()

	registry := prometheus.NewRegistry()
	metrics, err := otlp.NewMetrics("test", registry)
	require.NoError(t, err)
	receiver, err := otlp.NewReceiver(logrus.New(), &otlp.Config{}, meta, emit, metrics, otlp.Converter{
		EventName: admissionTestEvent, SchemaVersion: "eth.telemetry/0.5",
		Convert: func(_ *otlp.Record, event *xatu.DecoratedEvent) error {
			event.Event.Name = xatu.Event_OTEL_PQ_CONTEXT

			return nil
		},
	})
	require.NoError(t, err)

	return receiver, registry
}

func pqAdmissionEvent() *xatu.DecoratedEvent {
	return &xatu.DecoratedEvent{Event: &xatu.Event{Name: xatu.Event_OTEL_PQ_CONTEXT}}
}

func pqAdmissionRequest(count int) *collectorlogs.ExportLogsServiceRequest {
	str := func(key, value string) *commonv1.KeyValue {
		return &commonv1.KeyValue{Key: key, Value: &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: value}}}
	}

	logs := make([]*logsv1.LogRecord, 0, count)
	for i := range count {
		logs = append(logs, &logsv1.LogRecord{
			EventName: admissionTestEvent, TimeUnixNano: 1_785_000_000_000_000_000,
			Attributes: []*commonv1.KeyValue{
				str(otlp.AttributeSchemaVersion, "eth.telemetry/0.5"),
				{Key: otlp.AttributeEventSeq, Value: &commonv1.AnyValue{Value: &commonv1.AnyValue_IntValue{IntValue: int64(i + 1)}}},
				str(otlp.AttributeContextID, "context"),
				str(otlp.AttributeMode, "production"),
			},
		})
	}

	return &collectorlogs.ExportLogsServiceRequest{ResourceLogs: []*logsv1.ResourceLogs{{
		Resource: &resourcev1.Resource{Attributes: []*commonv1.KeyValue{
			str(otlp.AttributeNodeID, "node"),
			str(otlp.AttributeServiceName, "service"),
			str(otlp.AttributeProcessID, "f1303065-c098-4ea0-8d56-a5aca2a1cc5f"),
		}},
		ScopeLogs: []*logsv1.ScopeLogs{{LogRecords: logs}},
	}}}
}

func otlpResultValue(t *testing.T, gatherer prometheus.Gatherer, result string) float64 {
	t.Helper()

	return counterForLabel(t, gatherer, "test_otlp_log_records_total", "result", result)
}

func processorMetricValue(t *testing.T, sink *xatuoutput.Xatu, suffix string) float64 {
	t.Helper()

	sinkLabel := xatu.ImplementationLower() + "_output_xatu_" + sink.Name()

	return counterForLabel(t, prometheus.DefaultGatherer, "xatu_processor_"+suffix, "processor", sinkLabel)
}

func counterForLabel(t *testing.T, gatherer prometheus.Gatherer, family, label, value string) float64 {
	t.Helper()

	metrics, err := gatherer.Gather()
	require.NoError(t, err)

	for _, metricFamily := range metrics {
		if metricFamily.GetName() != family {
			continue
		}

		for _, metric := range metricFamily.GetMetric() {
			for _, pair := range metric.GetLabel() {
				if pair.GetName() == label && pair.GetValue() == value {
					return metric.GetCounter().GetValue()
				}
			}
		}
	}

	return 0
}
