package event_test

import (
	"context"
	"strings"
	"testing"

	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	metricsproto "github.com/ethpandaops/xatu/pkg/proto/telemetry/metrics"
	pqproto "github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/server/service/event-ingester/event"
)

func TestEventRouter_AllTypesHaveHandlers(t *testing.T) {
	// Create a new EventRouter instance
	router := event.NewEventRouter(nil, nil, nil)

	// Event types that should be skipped (deprecated, unimplemented, or unknown types)
	skippedEventTypes := map[string]string{
		"BEACON_API_ETH_V1_EVENTS_UNKNOWN": "unknown event type",
		"LIBP2P_TRACE_UNKNOWN":             "unknown event type",
		"LIBP2P_TRACE_DROP_RPC":            "not implemented yet",
	}

	// List of all event types from event_ingester.proto
	eventTypes := xatu.Event_Name_name

	for _, eventType := range eventTypes {
		if reason, skip := skippedEventTypes[eventType]; skip {
			t.Logf("Skipping event type %s: %s", eventType, reason)
			continue
		}

		// EXECUTION_CANONICAL_* (EL cannon) events are written directly to
		// ClickHouse by cannon and never traverse the server event-ingester (the
		// xatu-server output is rejected at cannon config validation), so they
		// intentionally have no server-side handler.
		if strings.HasPrefix(eventType, "EXECUTION_CANONICAL_") {
			t.Logf("Skipping event type %s: EL cannon writes directly to clickhouse", eventType)

			continue
		}

		exists := router.HasRoute(event.Type(eventType))

		assert.True(t, exists, "Handler for event type %s does not exist", eventType)
	}
}

func TestTelemetryEventValidate(t *testing.T) {
	envelope := &telemetry.Envelope{ProcessId: "11111111-1111-4111-8111-111111111111", EventSeq: wrapperspb.UInt64(0)}
	log := logrus.New()

	valid := &xatu.DecoratedEvent{Data: &xatu.DecoratedEvent_OtelPqDutyScheduled{OtelPqDutyScheduled: &pqproto.DutyScheduled{Envelope: envelope}}}
	require.NoError(t, event.NewTelemetryEvent(log, "OTEL_PQ_DUTY_SCHEDULED", valid).Validate(context.Background()))
	require.Error(t, event.NewTelemetryEvent(log, "OTEL_PQ_DUTY_COMPLETED", valid).Validate(context.Background()), "payload of another event type")

	noIdentity := &xatu.DecoratedEvent{Data: &xatu.DecoratedEvent_OtelPqContext{OtelPqContext: &pqproto.Context{Envelope: &telemetry.Envelope{}}}}
	require.Error(t, event.NewTelemetryEvent(log, "OTEL_PQ_CONTEXT", noIdentity).Validate(context.Background()))
	require.Error(t, event.NewTelemetryEvent(log, "OTEL_PQ_CONTEXT", &xatu.DecoratedEvent{}).Validate(context.Background()))

	point := &xatu.DecoratedEvent{Data: &xatu.DecoratedEvent_OtelMetricsSum{OtelMetricsSum: &metricsproto.Sum{Metric: &metricsproto.Metric{ProcessId: envelope.GetProcessId(), TimeUnixNs: wrapperspb.UInt64(1)}}}}
	require.NoError(t, event.NewTelemetryEvent(log, "OTEL_METRICS_SUM", point).Validate(context.Background()))
	require.Error(t, event.NewTelemetryEvent(log, "OTEL_METRICS_GAUGE", point).Validate(context.Background()), "payload of another event type")

	noProcess := &xatu.DecoratedEvent{Data: &xatu.DecoratedEvent_OtelMetricsGauge{OtelMetricsGauge: &metricsproto.Gauge{Metric: &metricsproto.Metric{TimeUnixNs: wrapperspb.UInt64(1)}}}}
	require.Error(t, event.NewTelemetryEvent(log, "OTEL_METRICS_GAUGE", noProcess).Validate(context.Background()))
}
