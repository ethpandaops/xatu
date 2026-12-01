package cl

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"strconv"
	"testing"
	"time"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	"github.com/stretchr/testify/require"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

type shapeCase struct {
	Name   string         `json:"name"`
	Record map[string]any `json:"record"`
}
type sequenceCase struct {
	Name     string           `json:"name"`
	Records  []map[string]any `json:"records"`
	Contexts int              `json:"expected_unresolved_contexts"` //nolint:tagliatelle // Exact published contract fixture/diagnostic key.
	Receipts int              `json:"expected_unresolved_receipts"` //nolint:tagliatelle // Exact published contract fixture/diagnostic key.
}
type conformance struct {
	Valid            []shapeCase    `json:"valid"`
	Invalid          []shapeCase    `json:"invalid"`
	ValidSequences   []sequenceCase `json:"valid_sequences"`   //nolint:tagliatelle // Exact published contract fixture/diagnostic key.
	InvalidSequences []sequenceCase `json:"invalid_sequences"` //nolint:tagliatelle // Exact published contract fixture/diagnostic key.
}

func readFixture(t *testing.T, path string, out any) {
	t.Helper()

	raw, err := os.ReadFile(path)
	require.NoError(t, err)

	d := json.NewDecoder(bytes.NewReader(raw))
	d.UseNumber()
	require.NoError(t, d.Decode(out))
}
func examples(t *testing.T) []map[string]any {
	t.Helper()

	var rows []map[string]any
	readFixture(t, "testdata/examples.json", &rows)

	return rows
}
func value(t *testing.T, v any) *commonv1.AnyValue {
	t.Helper()

	switch v := v.(type) {
	case string:
		return &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: v}}
	case json.Number:
		n, err := strconv.ParseInt(v.String(), 10, 64)
		require.NoError(t, err)

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_IntValue{IntValue: n}}
	case bool:
		return &commonv1.AnyValue{Value: &commonv1.AnyValue_BoolValue{BoolValue: v}}
	case []any:
		items := make([]*commonv1.AnyValue, 0, len(v))
		for _, item := range v {
			items = append(items, value(t, item))
		}

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_ArrayValue{ArrayValue: &commonv1.ArrayValue{Values: items}}}
	case map[string]any:
		items := make([]*commonv1.KeyValue, 0, len(v))
		for key, item := range v {
			items = append(items, &commonv1.KeyValue{Key: key, Value: value(t, item)})
		}

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_KvlistValue{KvlistValue: &commonv1.KeyValueList{Values: items}}}
	default:
		t.Fatalf("unsupported fixture %T", v)

		return nil
	}
}
func sourceRecord(t *testing.T, r map[string]any) *otlp.Record {
	t.Helper()

	seq, err := strconv.ParseUint(fmt.Sprint(r["event_seq"]), 10, 64)
	require.NoError(t, err)

	env := &telemetry.Envelope{NodeId: text(r, "node_id"), ServiceName: text(r, "service_name"), ProcessId: text(r, "process_id"), ContextId: text(r, "context_id"), Mode: text(r, "mode"), SchemaVersion: text(r, "schema_version"), EventSeq: wrapperspb.UInt64(seq)}
	ns, err := strconv.ParseInt(text(r, "timestamp_unix_ns"), 10, 64)
	require.NoError(t, err)

	out := &otlp.Record{EventName: text(r, "event_name"), Envelope: env, Time: time.Unix(0, ns)}
	for k, v := range object(r, "data") {
		out.Attributes = append(out.Attributes, &commonv1.KeyValue{Key: "eth.cl." + k, Value: value(t, v)})
	}

	if failure := failureType(r); failure != "" {
		out.Attributes = append(out.Attributes, &commonv1.KeyValue{Key: errorAttribute, Value: value(t, failure)})
	}

	return out
}
func convertFixture(t *testing.T, r map[string]any) *xatu.DecoratedEvent {
	t.Helper()
	source := sourceRecord(t, r)

	event := &xatu.DecoratedEvent{Event: &xatu.Event{DateTime: timestamppb.New(source.Time)}}
	for _, c := range Converters() {
		if c.EventName == source.EventName {
			require.NoError(t, c.Convert(source, event))

			return event
		}
	}

	t.Fatal("no converter")

	return nil
}
func TestPinnedContract(t *testing.T) {
	var cases conformance
	readFixture(t, "testdata/conformance.json", &cases)

	valid := cases.Valid
	for i, r := range examples(t) {
		valid = append(valid, shapeCase{Name: fmt.Sprint("example", i), Record: r})
	}

	for _, c := range valid {
		t.Run(c.Name, func(t *testing.T) {
			require.NoError(t, Validate(c.Record))
			event := convertFixture(t, c.Record)

			for _, vt := range []bool{false, true} {
				var (
					raw []byte
					err error
				)
				if vt {
					raw, err = event.MarshalVT()
				} else {
					raw, err = proto.Marshal(event)
				}

				require.NoError(t, err)

				var decoded xatu.DecoratedEvent
				if vt {
					err = decoded.UnmarshalVT(raw)
				} else {
					err = proto.Unmarshal(raw, &decoded)
				}

				require.NoError(t, err)
				roundtrip, err := DecodeEvent(&decoded)
				require.NoError(t, err)
				require.Equal(t, c.Record, roundtrip)
			}
		})
	}

	for _, c := range cases.Invalid {
		t.Run(c.Name, func(t *testing.T) { require.Error(t, Validate(c.Record)) })
	}

	for _, c := range cases.ValidSequences {
		t.Run(c.Name, func(t *testing.T) {
			got, err := CheckSequence(c.Records)
			require.NoError(t, err)
			require.Equal(t, c.Contexts, got.UnresolvedContexts)
			require.Equal(t, c.Receipts, got.UnresolvedReceipts)
		})
	}

	for _, c := range cases.InvalidSequences {
		t.Run(c.Name, func(t *testing.T) { _, err := CheckSequence(c.Records); require.Error(t, err) })
	}

	got, err := CheckSequence(examples(t))
	require.NoError(t, err)
	require.Zero(t, got)
}
func TestRejectAmbiguousWireValues(t *testing.T) {
	for _, kind := range []string{"pq_prefix", "double_seq", "duplicate_nested", "error_type", "unknown_field"} {
		t.Run(kind, func(t *testing.T) {
			r := sourceRecord(t, examples(t)[3])
			event := &xatu.DecoratedEvent{Event: &xatu.Event{DateTime: timestamppb.New(r.Time)}}

			switch kind {
			case "pq_prefix":
				r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: "pq.object", Value: value(t, "bad")})
			case "double_seq":
				for _, kv := range r.Attributes {
					if kv.GetKey() == "eth.cl.received" {
						kv.Value = &commonv1.AnyValue{Value: &commonv1.AnyValue_DoubleValue{DoubleValue: 123}}
					}
				}
			case "duplicate_nested":
				for _, kv := range r.Attributes {
					if kv.GetKey() == "eth.cl.message" {
						m := kv.GetValue().GetKvlistValue()
						m.Values = append(m.Values, m.GetValues()[0])
					}
				}
			case "error_type":
				r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: errorAttribute, Value: value(t, "fabricated")})
			case "unknown_field":
				r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: "eth.cl.unknown", Value: value(t, "bad")})
			}

			require.Error(t, Converters()[2].Convert(r, event))
		})
	}
}
func TestServerRejectsEnvelopeMismatch(t *testing.T) {
	event := convertFixture(t, examples(t)[3])
	payload, _ := Payload(event)
	payload.Envelope.ProcessId = "ffffffff-ffff-4fff-8fff-ffffffffffff"
	_, err := DecodeEvent(event)
	require.Error(t, err)
}

func TestServerRejectsMissingEnvelopeSequence(t *testing.T) {
	event := convertFixture(t, examples(t)[0])
	payload, _ := Payload(event)
	payload.Envelope.EventSeq = nil
	_, err := DecodeEvent(event)
	require.Error(t, err)
}

func TestLighthouseRecorderCapture(t *testing.T) {
	var records []map[string]any
	readFixture(t, "testdata/lighthouse-recorder.json", &records)
	require.NotEmpty(t, records)
	got, err := CheckSequence(records)
	require.NoError(t, err)
	require.Zero(t, got)

	for _, record := range records {
		event := convertFixture(t, record)
		roundtrip, err := DecodeEvent(event)
		require.NoError(t, err)
		require.Equal(t, record, roundtrip)
	}
}

func TestRejectStorageTimestampOverflow(t *testing.T) {
	r := examples(t)[2]
	object(object(r, "data"), "handoff")["unix_ns"] = "9999999999999999999"
	require.ErrorContains(t, Validate(r), "DateTime64")
}
