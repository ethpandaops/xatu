package event

import (
	"context"
	"fmt"

	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/traffic"
)

// TelemetryEvent is a client telemetry event a sentry received over OTLP. Its
// payload is the data oneof field named after its type and carries the shared
// telemetry envelope.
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

	payload, ok := m.Get(field).Message().Interface().(interface{ GetEnvelope() *telemetry.Envelope })
	if !ok {
		return fmt.Errorf("%s data has no telemetry envelope", e.eventType)
	}

	if payload.GetEnvelope().GetProcessId() == "" || payload.GetEnvelope().GetEventSeq() == nil {
		return fmt.Errorf("%s telemetry envelope is missing process_id or event_seq", e.eventType)
	}

	if _, name := traffic.Payload(e.event); name != "" {
		_, err := traffic.DecodeEvent(e.event)

		return err
	}

	return nil
}

func (e *TelemetryEvent) Filter(_ context.Context) bool {
	return false
}

func (e *TelemetryEvent) AppendServerMeta(_ context.Context, meta *xatu.ServerMeta) *xatu.ServerMeta {
	return meta
}
