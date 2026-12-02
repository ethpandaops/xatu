package event

import (
	"context"
	"fmt"

	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/metrics"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// TelemetryEvent is a client telemetry event or metric data point a sentry
// received over OTLP. Its payload is the data oneof field named after its type
// and carries the shared telemetry envelope or the metric identity.
type TelemetryEvent struct {
	log       observability.ContextualLogger
	eventType string
	event     *xatu.DecoratedEvent
}

// NewTelemetryEvent returns the telemetry event of eventType.
func NewTelemetryEvent(log observability.ContextualLogger, eventType string, event *xatu.DecoratedEvent) *TelemetryEvent {
	return &TelemetryEvent{
		log:       log.WithField("event", eventType),
		eventType: eventType,
		event:     event,
	}
}

func (e *TelemetryEvent) Type() string {
	return e.eventType
}

func (e *TelemetryEvent) Validate(_ context.Context) error {
	m := e.event.ProtoReflect()

	field := m.WhichOneof(m.Descriptor().Oneofs().ByName("data"))
	if field == nil || field.JSONName() != e.eventType {
		return fmt.Errorf("event data is not %s", e.eventType)
	}

	switch payload := m.Get(field).Message().Interface().(type) {
	case interface{ GetEnvelope() *telemetry.Envelope }:
		if payload.GetEnvelope().GetProcessId() == "" || payload.GetEnvelope().GetEventSeq() == nil {
			return fmt.Errorf("%s telemetry envelope is missing process_id or event_seq", e.eventType)
		}
	case interface{ GetMetric() *metrics.Metric }:
		if payload.GetMetric().GetProcessId() == "" || payload.GetMetric().GetTimeUnixNs() == nil {
			return fmt.Errorf("%s metric is missing process_id or time", e.eventType)
		}
	default:
		return fmt.Errorf("%s data has no telemetry envelope or metric", e.eventType)
	}

	return nil
}

func (e *TelemetryEvent) Filter(_ context.Context) bool {
	return false
}

func (e *TelemetryEvent) AppendServerMeta(_ context.Context, meta *xatu.ServerMeta) *xatu.ServerMeta {
	return meta
}
