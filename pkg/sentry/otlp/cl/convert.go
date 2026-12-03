// Package cl converts eth.cl.* client telemetry events (eth.telemetry/0.3, 0.4
// and 0.5) from OTLP log records into typed Xatu events.
package cl

import (
	"fmt"
	"strings"

	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

// SchemaVersion is the original supported version, retained for historical producers.
const SchemaVersion = "eth.telemetry/0.3"

// SchemaVersion04 uses explicit publication targets and abandonment cutoffs.
const SchemaVersion04 = "eth.telemetry/0.4"

// SchemaVersion05 renames object_published to object_publication, separates
// submission, admission and closure, and moves readiness to native stages.
const SchemaVersion05 = "eth.telemetry/0.5"

const (
	objectPrefix       = "eth.cl."
	trafficPrefix      = "eth.cl.traffic."
	pqPrefix           = "pq."
	errorTypeAttribute = "error.type"
)

// Converters registers the 0.3, 0.4 and 0.5 event versions.
func Converters() []otlp.Converter {
	legacy := converters03()

	all := append([]otlp.Converter(nil), legacy...)
	for _, c := range legacy {
		c.SchemaVersion = SchemaVersion04
		all = append(all, c)
	}

	for _, c := range legacy {
		if c.EventName != "eth.cl.object_published" {
			c.SchemaVersion = SchemaVersion05
			all = append(all, c)
		}
	}

	publication := converter("eth.cl.object_publication", objectPrefix, xatu.Event_OTEL_CL_OBJECT_PUBLICATION, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string {
		p := objectPublication(o, r)
		e.Data = &xatu.DecoratedEvent_OtelClObjectPublication{OtelClObjectPublication: p}

		return errorType(p.GetResult().GetOutcome(), p.GetResult().GetReason(), failed)
	})
	publication.SchemaVersion = SchemaVersion05

	return append(all, publication)
}

func converters03() []otlp.Converter {
	return []otlp.Converter{
		converter("eth.cl.context", objectPrefix, xatu.Event_OTEL_CL_CONTEXT, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string {
			e.Data = &xatu.DecoratedEvent_OtelClContext{OtelClContext: contextEvent(o, r)}

			return ""
		}),
		converter("eth.cl.object_published", objectPrefix, xatu.Event_OTEL_CL_OBJECT_PUBLISHED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string {
			p := objectPublished(o, r)
			e.Data = &xatu.DecoratedEvent_OtelClObjectPublished{OtelClObjectPublished: p}

			return errorType(p.GetOutcome(), p.GetReason(), "failed", "not_observed")
		}),
		converter("eth.cl.object_received", objectPrefix, xatu.Event_OTEL_CL_OBJECT_RECEIVED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string {
			e.Data = &xatu.DecoratedEvent_OtelClObjectReceived{OtelClObjectReceived: objectReceived(o, r)}

			return ""
		}),
		converter("eth.cl.object_processed", objectPrefix, xatu.Event_OTEL_CL_OBJECT_PROCESSED, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string {
			if r.Envelope.GetSchemaVersion() == SchemaVersion05 {
				p := objectProcessed05(o, r)
				e.Data = &xatu.DecoratedEvent_OtelClObjectProcessed{OtelClObjectProcessed: p}

				if t := errorType(p.GetOutcome(), p.GetReason(), processFailed05...); t != "" {
					return t
				}

				return errorType(p.GetAdmission().GetOutcome(), p.GetAdmission().GetReason(), rejected)
			}

			p := objectProcessed(o, r)
			e.Data = &xatu.DecoratedEvent_OtelClObjectProcessed{OtelClObjectProcessed: p}

			return errorType(p.GetOutcome(), p.GetReason(), "rejected", "decode_error", "error", "dropped", "expired", "cancelled")
		}),
		converter("eth.cl.object_stage", objectPrefix, xatu.Event_OTEL_CL_OBJECT_STAGE, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string {
			p := objectStage(o, r)
			e.Data = &xatu.DecoratedEvent_OtelClObjectStage{OtelClObjectStage: p}

			if r.Envelope.GetSchemaVersion() == SchemaVersion05 {
				return errorType(p.GetOutcome(), p.GetReason(), "invalid", "error")
			}

			return errorType(p.GetOutcome(), p.GetReason(), "invalid", "error", "cancelled")
		}),
		converter("eth.cl.traffic_context", trafficPrefix, xatu.Event_OTEL_CL_TRAFFIC_CONTEXT, func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string {
			e.Data = &xatu.DecoratedEvent_OtelClTrafficContext{OtelClTrafficContext: trafficContext(o, r)}

			return ""
		}),
	}
}

// decodeFunc decodes the payload into event.Data and returns the error.type
// the decoded outcome requires, or "" when it must be absent.
type decodeFunc func(o *otlp.Object, r *otlp.Record, e *xatu.DecoratedEvent) string

func converter(name, prefix string, eventName xatu.Event_Name, decode decodeFunc) otlp.Converter {
	return otlp.Converter{
		EventName:     name,
		SchemaVersion: SchemaVersion,
		Convert: func(r *otlp.Record, e *xatu.DecoratedEvent) error {
			var d otlp.Decoder

			attrs, errorType := payloadAttributes(&d, r, prefix)
			payload := d.Object("cl", attrs)
			wantErrorType := decode(payload, r, e)
			payload.Done()

			if d.Err() == nil && errorType != wantErrorType {
				d.Fail(errorTypeAttribute, "%q does not match the outcome, want %q", errorType, wantErrorType)
			}

			if err := d.Err(); err != nil {
				return fmt.Errorf("%s: %w", name, err)
			}

			e.Event.Name = eventName

			return nil
		},
	}
}

// payloadAttributes returns the attributes in prefix with the prefix removed
// and the error.type attribute. eth.cl.* attributes outside prefix and pq.*
// attributes fail.
func payloadAttributes(d *otlp.Decoder, r *otlp.Record, prefix string) (kvs []*commonv1.KeyValue, errorType string) {
	for _, kv := range r.Attributes {
		key := kv.GetKey()

		switch {
		case key == errorTypeAttribute:
			errorType = d.StringValue(key, kv.GetValue())
		case strings.HasPrefix(key, pqPrefix):
			d.Fail(key, "pq attribute on an eth.cl record")
		case strings.HasPrefix(key, prefix) && (prefix == trafficPrefix || !strings.HasPrefix(key, trafficPrefix)):
			kvs = append(kvs, &commonv1.KeyValue{Key: strings.TrimPrefix(key, prefix), Value: kv.GetValue()})
		case strings.HasPrefix(key, objectPrefix):
			d.Fail(key, "attribute outside the %s* namespace of this event", prefix)
		}
	}

	return kvs, errorType
}

func errorType(outcome, reason string, failures ...string) string {
	for _, f := range failures {
		if outcome == f {
			if reason != "" && reason != "none" {
				return reason
			}

			return outcome
		}
	}

	return ""
}
