package infra

import (
	"bytes"
	"encoding/json"
	"math"
	"os"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/stretchr/testify/require"
	collectorv1 "go.opentelemetry.io/proto/otlp/collector/logs/v1"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

func load(t *testing.T, name string) []map[string]any {
	t.Helper()

	raw, err := os.ReadFile("testdata/" + name)
	require.NoError(t, err)

	var out []map[string]any

	d := json.NewDecoder(bytes.NewReader(raw))
	d.UseNumber()
	require.NoError(t, d.Decode(&out))

	return out
}
func av(v any) *commonv1.AnyValue {
	a := &commonv1.AnyValue{}

	switch x := v.(type) {
	case string:
		a.Value = &commonv1.AnyValue_StringValue{StringValue: x}
	case bool:
		a.Value = &commonv1.AnyValue_BoolValue{BoolValue: x}
	case json.Number:
		n, _ := x.Int64()
		a.Value = &commonv1.AnyValue_IntValue{IntValue: n}
	case []any:
		values := make([]*commonv1.AnyValue, 0, len(x))
		for _, v := range x {
			values = append(values, av(v))
		}

		a.Value = &commonv1.AnyValue_ArrayValue{ArrayValue: &commonv1.ArrayValue{Values: values}}
	case map[string]any:
		values := make([]*commonv1.KeyValue, 0, len(x))
		for k, v := range x {
			values = append(values, &commonv1.KeyValue{Key: k, Value: av(v)})
		}

		a.Value = &commonv1.AnyValue_KvlistValue{KvlistValue: &commonv1.KeyValueList{Values: values}}
	}

	return a
}
func record(f map[string]any) *otlp.Record {
	r := &otlp.Record{EventName: Text(f, "event_name"), Time: time.Unix(0, int64(Num(f, "timestamp_unix_ns"))), Envelope: &telemetry.Envelope{NodeId: Text(f, "node_id"), ServiceName: Text(f, "service_name"), ProcessId: Text(f, "process_id"), ContextId: Text(f, "context_id"), SchemaVersion: Text(f, "schema_version"), Mode: Text(f, "mode"), EventSeq: wrapperspb.UInt64(Num(f, "event_seq"))}}
	for k, v := range Obj(f, "data") {
		r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: "eth.infra.network." + k, Value: av(v)})
	}

	r.ResourceAttributes = []*commonv1.KeyValue{{Key: "host.id", Value: av(strings.TrimPrefix(r.Envelope.GetNodeId(), "infra/"))}}

	return r
}
func converted(r *otlp.Record) (*xatu.DecoratedEvent, error) {
	e := &xatu.DecoratedEvent{Event: &xatu.Event{DateTime: timestamppb.New(r.Time)}}

	return e, convert(r, e)
}
func TestContractExamplesAndActualCapture(t *testing.T) {
	for _, file := range []string{"infra.examples.json", "infra.queue.examples.json", "brakebear-capture.json"} {
		t.Run(file, func(t *testing.T) {
			for _, f := range load(t, file) {
				e, err := converted(record(f))
				require.NoError(t, err)
				wire, err := proto.Marshal(e)
				require.NoError(t, err)

				var round xatu.DecoratedEvent
				require.NoError(t, proto.Unmarshal(wire, &round))
				require.True(t, proto.Equal(e, &round))
			}
		})
	}
}
func TestActualOTLPWireCaptures(t *testing.T) {
	for _, file := range []string{"brakebear-request-0.pb", "brakebear-request-1.pb"} {
		b, err := os.ReadFile("testdata/" + file)
		require.NoError(t, err)

		var req collectorv1.ExportLogsServiceRequest
		require.NoError(t, proto.Unmarshal(b, &req))

		count := 0

		for _, resource := range req.GetResourceLogs() {
			for _, scope := range resource.GetScopeLogs() {
				for _, log := range scope.GetLogRecords() {
					// Exercise the exact nested AnyValue payload captured from Brakebear's exporter.
					var d otlp.Decoder

					res := d.Object("resource", resource.GetResource().GetAttributes())
					attrs := d.Object("attrs", log.GetAttributes())

					r := &otlp.Record{EventName: log.GetEventName(), Time: time.Unix(0, int64(log.GetTimeUnixNano())), ResourceAttributes: resource.GetResource().GetAttributes(), Envelope: &telemetry.Envelope{NodeId: res.String("eth.node.id", true), ServiceName: res.String("service.name", true), ProcessId: res.String("service.instance.id", true), SchemaVersion: attrs.String("eth.telemetry.schema_version", true), ContextId: attrs.String("eth.telemetry.context_id", true), Mode: attrs.String("eth.telemetry.mode", true), EventSeq: attrs.UInt("eth.telemetry.event_seq", true, 0)}}
					for _, kv := range log.GetAttributes() {
						if !strings.HasPrefix(kv.GetKey(), "eth.telemetry.") {
							r.Attributes = append(r.Attributes, kv)
						}
					}

					require.NoError(t, d.Err())

					_, err := converted(r)
					require.NoError(t, err)

					count++
				}
			}
		}

		require.Positive(t, count)
	}
}
func TestExactUnsignedAndMissingValues(t *testing.T) {
	f := load(t, "infra.queue.examples.json")[1]
	d := Obj(f, "data")
	o := Map(List(d, "observations")[0])
	values := List(o, "values")
	require.GreaterOrEqual(t, len(values), 3)
	values[0] = "0"
	values[1] = strconv.FormatUint(math.MaxUint64, 10)
	values[2] = map[string]any{"missing": "not_observed"}
	e, err := converted(record(f))
	require.NoError(t, err)

	p := e.GetOtelInfraNetworkSamples()
	require.Equal(t, []uint64{0, math.MaxUint64, 0}, p.GetObservationsValues()[:3])
	require.Equal(t, []string{"", "", "not_observed"}, p.GetObservationsValuesMissing()[:3])

	wire, err := proto.Marshal(e)
	require.NoError(t, err)

	var round xatu.DecoratedEvent
	require.NoError(t, proto.Unmarshal(wire, &round))
	require.True(t, proto.Equal(e, &round))
}
func TestRejectMalformedWithoutContextLookup(t *testing.T) {
	tests := []struct {
		name   string
		mutate func(map[string]any)
	}{
		{"missing observations", func(f map[string]any) { delete(Obj(f, "data"), "observations") }},
		{"missing window start", func(f map[string]any) { delete(Obj(f, "data"), "window_start_mono_ns") }},
		{"invalid missing reason", func(f map[string]any) {
			Map(List(Obj(f, "data"), "observations")[0])["values"] = []any{map[string]any{"missing": "invented"}}
		}},
		{"duplicate poll", func(f map[string]any) {
			d := Obj(f, "data")
			d["observations"] = append(List(d, "observations"), List(d, "observations")[0])
		}},
		{"fabricated timeout value", func(f map[string]any) {
			o := Map(List(Obj(f, "data"), "observations")[0])
			o["status"] = "timeout"
			o["values"] = []any{"0"}
		}},
		{"missed poll accounting", func(f map[string]any) {
			Map(List(Obj(f, "data"), "source_results")[0])["missed_polls"] = json.Number("10")
		}},
		{"unknown field", func(f map[string]any) { Obj(f, "data")["secret"] = "no" }},
		{"overflow", func(f map[string]any) {
			Map(List(Obj(f, "data"), "observations")[0])["values"] = []any{"18446744073709551616"}
		}},
		{"numeric instead of decimal", func(f map[string]any) {
			Map(List(Obj(f, "data"), "observations")[0])["values"] = []any{json.Number("1")}
		}},
		{"fragment", func(f map[string]any) { Obj(f, "data")["fragment_index"] = json.Number("16") }},
		{"host identity", func(f map[string]any) { f["node_id"] = "different" }},
		{"nanoseconds overflow", func(f map[string]any) { Obj(Obj(f, "data"), "anchor")["mono_ns"] = "9223372036854775808" }},
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			f := load(t, "infra.examples.json")[1]
			tc.mutate(f)
			_, err := converted(record(f))
			require.Error(t, err)
		})
	}
	// A fragment arriving before its context must still be retained.
	_, err := converted(record(load(t, "infra.examples.json")[1]))
	require.NoError(t, err)
}

func TestLocalContractConformance(t *testing.T) {
	raw, err := os.ReadFile("testdata/infra.conformance.json")
	require.NoError(t, err)

	var fixture struct {
		Cases []struct {
			Name   string           `json:"name"`
			Valid  bool             `json:"valid"`
			Events []map[string]any `json:"events"`
		} `json:"cases"`
	}

	d := json.NewDecoder(bytes.NewReader(raw))
	d.UseNumber()
	require.NoError(t, d.Decode(&fixture))
	// Cross-event/context consistency belongs to analysis. These are the fixture
	// failures detectable from a single structurally valid record alone.
	localFailures := map[string]bool{"uint64-overflow": true, "negative-counter": true, "read-end-before-start": true, "wrong-clock-process": true, "missing-source-result": true, "extra-secret-field": true, "invalid-fragment-index": true, "declared-provider-without-cap": true, "silent-loss-in-poll-count": true, "timeout-with-fabricated-value": true, "nanosecond-storage-overflow": true}
	for _, tc := range fixture.Cases {
		if !tc.Valid && !localFailures[tc.Name] {
			continue
		}

		t.Run(tc.Name, func(t *testing.T) {
			failures := 0

			for _, f := range tc.Events {
				_, err := converted(record(f))
				if err != nil {
					failures++
				}
			}

			if tc.Valid {
				require.Zero(t, failures)
			} else {
				require.Positive(t, failures)
			}
		})
	}
}

// Synthetic readback values on a real captured context, coordinated with
// Brakebear's review fixes. Link txqueuelen is not a proven leaf qdisc limit.
func readbackContext(t *testing.T) map[string]any {
	t.Helper()
	f := load(t, "brakebear-capture.json")[0]
	f["context_id"] = "readback-context"

	f["event_seq"] = json.Number("900")
	for _, raw := range List(Obj(f, "data"), "sources") {
		source := Map(raw)
		config := Obj(source, "config")
		config["status"] = "partial"

		config["detail_gap"] = "unsupported_kind"
		if Text(source, "kind") == "link" {
			config["parameters"] = []any{map[string]any{"name": "tx_queue_len_packets", "value": "32", "source": "kernel_netlink"}}
		} else {
			config["parameters"] = []any{
				map[string]any{"name": "burst_bytes", "value": "1500", "source": "kernel_netlink"},
				map[string]any{"name": "cburst_bytes", "value": "3000", "source": "kernel_netlink"},
				map[string]any{"name": "queue_limit_packets", "value": "32", "source": "kernel_netlink"},
			}
		}
	}

	return f
}

func TestReadbackParameters(t *testing.T) {
	f := readbackContext(t)
	event, err := converted(record(f))
	require.NoError(t, err)

	names := event.GetOtelInfraNetworkContext().GetSourcesConfigParametersName()
	require.Contains(t, names, "tx_queue_len_packets")
	require.Contains(t, names, "burst_bytes")
	require.Contains(t, names, "queue_limit_packets")

	wire, err := proto.Marshal(event)
	require.NoError(t, err)

	var round xatu.DecoratedEvent
	require.NoError(t, proto.Unmarshal(wire, &round))
	require.True(t, proto.Equal(event, &round))

	for _, raw := range List(Obj(f, "data"), "sources") {
		source := Map(raw)
		if Text(source, "kind") != "link" {
			Obj(source, "config")["parameters"] = []any{map[string]any{"name": "tx_queue_len_packets", "value": "32", "source": "kernel_netlink"}}

			break
		}
	}

	_, err = converted(record(f))
	require.ErrorContains(t, err, "link setting")
}
