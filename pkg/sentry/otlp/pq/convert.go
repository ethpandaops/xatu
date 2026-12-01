// Package pq converts pq.* client telemetry events (eth.telemetry/0.3) from
// OTLP log records into typed Xatu events.
package pq

import (
	"fmt"
	"strings"

	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

// SchemaVersion is the eth.telemetry schema version these converters accept.
const SchemaVersion = "eth.telemetry/0.3"

const attributePrefix = "pq."

// Converters returns a converter for each pq.* event of SchemaVersion.
func Converters() []otlp.Converter {
	return []otlp.Converter{
		converter("pq.context", xatu.Event_OTEL_PQ_CONTEXT, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqContext{OtelPqContext: contextEvent(o, r)}
		}),
		converter("pq.aggregate_received", xatu.Event_OTEL_PQ_AGGREGATE_RECEIVED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqAggregateReceived{OtelPqAggregateReceived: &pq.AggregateReceived{
				Envelope: r.Envelope,
				Message:  message(o, "message", false),
				Attempt:  ref(o, "attempt", true),
				Received: timeOf(o, "received", true),
			}}
		}),
		converter("pq.aggregate_processed", xatu.Event_OTEL_PQ_AGGREGATE_PROCESSED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqAggregateProcessed{OtelPqAggregateProcessed: aggregateProcessed(o, r)}
		}),
		converter("pq.aggregate_published", xatu.Event_OTEL_PQ_AGGREGATE_PUBLISHED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqAggregatePublished{OtelPqAggregatePublished: aggregatePublished(o, r)}
		}),
		converter("pq.validation_batch", xatu.Event_OTEL_PQ_VALIDATION_BATCH, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqValidationBatch{OtelPqValidationBatch: validationBatch(o, r)}
		}),
		converter("pq.operation_admitted", xatu.Event_OTEL_PQ_OPERATION_ADMITTED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqOperationAdmitted{OtelPqOperationAdmitted: &pq.OperationAdmitted{
				Envelope:              r.Envelope,
				Operation:             ref(o, "operation", true),
				Duty:                  ref(o, "duty", false),
				DutyRevision:          o.UInt("duty_revision", false, 0),
				Workload:              workload(o, "workload"),
				Queued:                timeOf(o, "queued", true),
				SubmissionConcurrency: submissionConcurrency(o, "submission_concurrency"),
			}}
		}),
		converter("pq.operation_completed", xatu.Event_OTEL_PQ_OPERATION_COMPLETED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqOperationCompleted{OtelPqOperationCompleted: operationCompleted(o, r)}
		}),
		converter("pq.duty_scheduled", xatu.Event_OTEL_PQ_DUTY_SCHEDULED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqDutyScheduled{OtelPqDutyScheduled: &pq.DutyScheduled{
				Envelope:           r.Envelope,
				Duty:               ref(o, "duty", true),
				Revision:           o.UInt("revision", true, 0),
				Kind:               o.Enum("kind", true, "committee", "proposal"),
				Slot:               o.UInt("slot", true, 0),
				Known:              timeOf(o, "known", true),
				CollectionUnixNs:   o.UnixNano("collection_unix_ns", false),
				BroadcastUnixNs:    o.UnixNano("broadcast_unix_ns", false),
				ProposalUnixNs:     o.UnixNano("proposal_unix_ns", false),
				AggregatorPosition: o.UInt("aggregator_position", false, 0),
				CommitteeIndex:     o.UInt("committee_index", false, 0),
				CommitteeMembers:   o.UInt("committee_members", false, 1),
				CommitteesPerSlot:  o.UInt("committees_per_slot", false, 1),
			}}
		}),
		converter("pq.duty_completed", xatu.Event_OTEL_PQ_DUTY_COMPLETED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqDutyCompleted{OtelPqDutyCompleted: dutyCompleted(o, r)}
		}),
		converter("pq.aggregate_traffic", xatu.Event_OTEL_PQ_AGGREGATE_TRAFFIC, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) {
			e.Data = &xatu.DecoratedEvent_OtelPqAggregateTraffic{OtelPqAggregateTraffic: aggregateTraffic(o, r)}
		}),
	}
}

func converter(name string, eventName xatu.Event_Name, decode func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent)) otlp.Converter {
	return otlp.Converter{
		EventName:     name,
		SchemaVersion: SchemaVersion,
		Convert: func(r *otlp.Record, e *xatu.DecoratedEvent) error {
			var d otlp.Decoder

			payload := d.Object("pq", payloadAttributes(r))
			decode(payload, r, e)
			payload.Done()

			if err := d.Err(); err != nil {
				return fmt.Errorf("%s: %w", name, err)
			}

			e.Event.Name = eventName

			return nil
		},
	}
}

func payloadAttributes(r *otlp.Record) []*commonv1.KeyValue {
	kvs := make([]*commonv1.KeyValue, 0, len(r.Attributes))

	for _, kv := range r.Attributes {
		if key, ok := strings.CutPrefix(kv.GetKey(), attributePrefix); ok {
			kvs = append(kvs, &commonv1.KeyValue{Key: key, Value: kv.GetValue()})
		}
	}

	return kvs
}
