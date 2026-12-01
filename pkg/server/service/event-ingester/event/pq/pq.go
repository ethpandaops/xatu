// Package pq handles pq.* client telemetry events that sentries receive over
// OTLP logs.
package pq

import (
	"context"
	"errors"

	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// Event types of the pq.* telemetry events.
const (
	ContextType            = "PQ_CONTEXT"
	AggregateReceivedType  = "PQ_AGGREGATE_RECEIVED"
	AggregateProcessedType = "PQ_AGGREGATE_PROCESSED"
	AggregatePublishedType = "PQ_AGGREGATE_PUBLISHED"
	ValidationBatchType    = "PQ_VALIDATION_BATCH"
	OperationAdmittedType  = "PQ_OPERATION_ADMITTED"
	OperationCompletedType = "PQ_OPERATION_COMPLETED"
	DutyScheduledType      = "PQ_DUTY_SCHEDULED"
	DutyCompletedType      = "PQ_DUTY_COMPLETED"
	AggregateTrafficType   = "PQ_AGGREGATE_TRAFFIC"
)

// Types lists every pq.* event type.
var Types = []string{
	ContextType,
	AggregateReceivedType,
	AggregateProcessedType,
	AggregatePublishedType,
	ValidationBatchType,
	OperationAdmittedType,
	OperationCompletedType,
	DutyScheduledType,
	DutyCompletedType,
	AggregateTrafficType,
}

type envelopePayload interface {
	GetEnvelope() *telemetry.Envelope
}

// Event is a pq.* telemetry event.
type Event struct {
	log       observability.ContextualLogger
	eventType string
	event     *xatu.DecoratedEvent
}

// New returns the pq.* event of eventType.
func New(log observability.ContextualLogger, eventType string, event *xatu.DecoratedEvent) *Event {
	return &Event{
		log:       log.WithField("event", eventType),
		eventType: eventType,
		event:     event,
	}
}

func (e *Event) Type() string {
	return e.eventType
}

func (e *Event) Validate(_ context.Context) error {
	payload, ok := e.payload()
	if !ok {
		return errors.New("failed to cast event data")
	}

	if payload.GetEnvelope().GetProcessId() == "" || payload.GetEnvelope().GetEventSeq() == nil {
		return errors.New("telemetry envelope is missing process_id or event_seq")
	}

	return nil
}

func (e *Event) payload() (envelopePayload, bool) {
	var payload envelopePayload

	switch e.eventType {
	case ContextType:
		payload = e.event.GetPqContext()
	case AggregateReceivedType:
		payload = e.event.GetPqAggregateReceived()
	case AggregateProcessedType:
		payload = e.event.GetPqAggregateProcessed()
	case AggregatePublishedType:
		payload = e.event.GetPqAggregatePublished()
	case ValidationBatchType:
		payload = e.event.GetPqValidationBatch()
	case OperationAdmittedType:
		payload = e.event.GetPqOperationAdmitted()
	case OperationCompletedType:
		payload = e.event.GetPqOperationCompleted()
	case DutyScheduledType:
		payload = e.event.GetPqDutyScheduled()
	case DutyCompletedType:
		payload = e.event.GetPqDutyCompleted()
	case AggregateTrafficType:
		payload = e.event.GetPqAggregateTraffic()
	}

	return payload, payload != nil && payload.GetEnvelope() != nil
}

func (e *Event) Filter(_ context.Context) bool {
	return false
}

func (e *Event) AppendServerMeta(_ context.Context, meta *xatu.ServerMeta) *xatu.ServerMeta {
	return meta
}
