// Package cl receives the opt-in eth.cl.* object timing family. The pinned
// schema is from ethDreamer/pq-measurement-spec commit 31f70ac344840700cafdb9560f91296078236a90.
package cl

import (
	"bytes"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"strings"
	"sync"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	clproto "github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	"github.com/santhosh-tekuri/jsonschema/v6"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
)

const SchemaVersion = "eth.telemetry/0.3"

//go:embed schema.json
var schemaJSON []byte
var schemaOnce sync.Once
var compiledSchema *jsonschema.Schema
var errSchema error

// Names are exact registered names, not prefix-based acceptance.
var Names = []string{eventContext, eventPublished, eventReceived, eventProcessed, eventStage}

func schema() (*jsonschema.Schema, error) {
	schemaOnce.Do(func() {
		var doc any

		doc, errSchema = jsonschema.UnmarshalJSON(bytes.NewReader(schemaJSON))
		if errSchema != nil {
			return
		}

		c := jsonschema.NewCompiler()
		c.AssertFormat()

		errSchema = c.AddResource("https://xatu.local/cl.schema.json", doc)
		if errSchema != nil {
			return
		}

		compiledSchema, errSchema = c.Compile("https://xatu.local/cl.schema.json")
	})

	return compiledSchema, errSchema
}

// Converters registers each CL event separately under the unchanged envelope version.
func Converters() []otlp.Converter {
	out := make([]otlp.Converter, 0, len(Names))
	for _, name := range Names {
		out = append(out, otlp.Converter{EventName: name, SchemaVersion: SchemaVersion, Convert: func(r *otlp.Record, e *xatu.DecoratedEvent) error {
			data := map[string]any{}

			var errorType string

			for _, kv := range r.Attributes {
				if strings.HasPrefix(kv.GetKey(), "pq.") {
					return errors.New("PQ payload attribute on CL record")
				}

				if kv.GetKey() == errorAttribute {
					value, ok := kv.GetValue().GetValue().(*commonv1.AnyValue_StringValue)
					if !ok {
						return errors.New("error.type must be string")
					}

					errorType = value.StringValue
				}

				key, ok := strings.CutPrefix(kv.GetKey(), "eth.cl.")
				if !ok {
					continue
				}

				if _, exists := data[key]; exists {
					return fmt.Errorf("duplicate CL attribute %s", key)
				}

				value, err := fromOTLP(kv.GetValue(), 0)
				if err != nil {
					return fmt.Errorf("%s: %w", key, err)
				}

				data[key] = value
			}

			record := Normalized(r.EventName, strconv.FormatInt(r.Time.UnixNano(), 10), r.Envelope, data)
			if err := Validate(record); err != nil {
				return err
			}

			if errorType != failureType(record) {
				return errors.New("error.type differs from recorded outcome/reason")
			}

			raw, err := json.Marshal(record)
			if err != nil {
				return err
			}

			payload := &clproto.Record{Envelope: r.Envelope, CanonicalRecordJson: string(raw)}
			switch r.EventName {
			case Names[0]:
				e.Event.Name = xatu.Event_OTEL_CL_CONTEXT
				e.Data = &xatu.DecoratedEvent_OtelClContext{OtelClContext: payload}
			case Names[1]:
				e.Event.Name = xatu.Event_OTEL_CL_OBJECT_PUBLISHED
				e.Data = &xatu.DecoratedEvent_OtelClObjectPublished{OtelClObjectPublished: payload}
			case Names[2]:
				e.Event.Name = xatu.Event_OTEL_CL_OBJECT_RECEIVED
				e.Data = &xatu.DecoratedEvent_OtelClObjectReceived{OtelClObjectReceived: payload}
			case Names[3]:
				e.Event.Name = xatu.Event_OTEL_CL_OBJECT_PROCESSED
				e.Data = &xatu.DecoratedEvent_OtelClObjectProcessed{OtelClObjectProcessed: payload}
			case eventStage:
				e.Event.Name = xatu.Event_OTEL_CL_OBJECT_STAGE
				e.Data = &xatu.DecoratedEvent_OtelClObjectStage{OtelClObjectStage: payload}
			default:
				return errors.New("unknown CL event")
			}

			return nil
		}})
	}

	return out
}

// Normalized restores the exact common envelope around a lossless data object.
func Normalized(name, timestamp string, envelope *telemetry.Envelope, data map[string]any) map[string]any {
	return map[string]any{"event_name": name, "schema_version": envelope.GetSchemaVersion(), "node_id": envelope.GetNodeId(), "service_name": envelope.GetServiceName(), "process_id": envelope.GetProcessId(), "context_id": envelope.GetContextId(), "event_seq": json.Number(strconv.FormatUint(envelope.GetEventSeq().GetValue(), 10)), "mode": envelope.GetMode(), "timestamp_unix_ns": timestamp, "data": data}
}

func fromOTLP(v *commonv1.AnyValue, depth int) (any, error) {
	if depth > 32 {
		return nil, errors.New("CL attribute nesting exceeds limit")
	}

	switch value := v.GetValue().(type) {
	case *commonv1.AnyValue_StringValue:
		return value.StringValue, nil
	case *commonv1.AnyValue_IntValue:
		return json.Number(strconv.FormatInt(value.IntValue, 10)), nil
	case *commonv1.AnyValue_BoolValue:
		return value.BoolValue, nil
	case *commonv1.AnyValue_ArrayValue:
		out := make([]any, 0, len(value.ArrayValue.GetValues()))
		for _, item := range value.ArrayValue.GetValues() {
			x, err := fromOTLP(item, depth+1)
			if err != nil {
				return nil, err
			}

			out = append(out, x)
		}

		return out, nil
	case *commonv1.AnyValue_KvlistValue:
		out := map[string]any{}
		for _, item := range value.KvlistValue.GetValues() {
			if _, ok := out[item.GetKey()]; ok {
				return nil, errors.New("duplicate nested CL key")
			}

			x, err := fromOTLP(item.GetValue(), depth+1)
			if err != nil {
				return nil, err
			}

			out[item.GetKey()] = x
		}

		return out, nil
	default:
		return nil, errors.New("CL attributes must use exact integer/string/map/array/bool values")
	}
}

func failureType(r map[string]any) string {
	d := object(r, "data")
	outcome := text(d, "outcome")
	failures := map[string]bool{}

	switch text(r, "event_name") {
	case eventPublished:
		failures = map[string]bool{"failed": true, "not_observed": true}
	case eventStage:
		failures = map[string]bool{invalidOutcome: true, errorOutcome: true, cancelledOutcome: true}
	case eventProcessed:
		for _, v := range []string{"rejected", "decode_error", errorOutcome, "dropped", "expired", cancelledOutcome} {
			failures[v] = true
		}
	}

	if !failures[outcome] {
		return ""
	}

	reason := text(d, "reason")
	if reason != "" && reason != "none" {
		return reason
	}

	return outcome
}
