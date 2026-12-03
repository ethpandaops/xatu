package cl_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"slices"
	"sort"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/stretchr/testify/require"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	tabledefs "github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
)

const (
	context            = "eth.cl.context"
	published          = "eth.cl.object_published"
	received           = "eth.cl.object_received"
	processed          = "eth.cl.object_processed"
	stage              = "eth.cl.object_stage"
	trafficContext     = "eth.cl.traffic_context"
	unknownField       = "unknown field"
	notEmittingProcess = "is not the emitting process"
)

//nolint:tagliatelle // field names of the external fixture
type fixture struct {
	EventName string         `json:"event_name"`
	NodeID    string         `json:"node_id"`
	Service   string         `json:"service_name"`
	ProcessID string         `json:"process_id"`
	ContextID string         `json:"context_id"`
	Mode      string         `json:"mode"`
	Schema    string         `json:"schema_version"`
	Timestamp string         `json:"timestamp_unix_ns"`
	EventSeq  uint64         `json:"event_seq"`
	Data      map[string]any `json:"data"`
}

func load(t *testing.T, path string) []fixture {
	t.Helper()

	raw, err := os.ReadFile(path)
	require.NoError(t, err)

	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()

	var fixtures []fixture

	require.NoError(t, decoder.Decode(&fixtures))

	return fixtures
}

func captures(t *testing.T) []fixture {
	t.Helper()

	return append(load(t, "testdata/lighthouse-recorder.json"), load(t, "testdata/lighthouse-traffic-context.json")...)
}

func anyValue(t *testing.T, v any) *commonv1.AnyValue {
	t.Helper()

	switch v := v.(type) {
	case string:
		return &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: v}}
	case bool:
		return &commonv1.AnyValue{Value: &commonv1.AnyValue_BoolValue{BoolValue: v}}
	case json.Number:
		n, err := v.Int64()
		require.NoError(t, err)

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_IntValue{IntValue: n}}
	case []any:
		values := make([]*commonv1.AnyValue, len(v))
		for i, e := range v {
			values[i] = anyValue(t, e)
		}

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_ArrayValue{ArrayValue: &commonv1.ArrayValue{Values: values}}}
	case map[string]any:
		return &commonv1.AnyValue{Value: &commonv1.AnyValue_KvlistValue{KvlistValue: &commonv1.KeyValueList{Values: keyValues(t, "", v)}}}
	}

	t.Fatalf("unexpected value %T", v)

	return nil
}

func keyValues(t *testing.T, prefix string, m map[string]any) []*commonv1.KeyValue {
	t.Helper()

	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}

	sort.Strings(keys)

	kvs := make([]*commonv1.KeyValue, len(keys))
	for i, k := range keys {
		kvs[i] = &commonv1.KeyValue{Key: prefix + k, Value: anyValue(t, m[k])}
	}

	return kvs
}

var failures = map[string][]string{
	published: {"failed", "not_observed"},
	processed: {"rejected", "decode_error", "error", "dropped", "expired", "cancelled"},
	stage:     {"invalid", "error", "cancelled"},
}

func record(t *testing.T, f fixture) *otlp.Record {
	t.Helper()

	ns, err := strconv.ParseInt(f.Timestamp, 10, 64)
	require.NoError(t, err)

	prefix := "eth.cl."
	if f.EventName == trafficContext {
		prefix = "eth.cl.traffic."
	}

	attrs := keyValues(t, prefix, f.Data)

	outcome, _ := f.Data["outcome"].(string)
	for _, failure := range failures[f.EventName] {
		if outcome == failure {
			errorType := outcome
			if reason, _ := f.Data["reason"].(string); reason != "none" {
				errorType = reason
			}

			attrs = append(attrs, &commonv1.KeyValue{Key: "error.type", Value: anyValue(t, errorType)})
		}
	}

	return &otlp.Record{
		EventName: f.EventName,
		Time:      time.Unix(0, ns).UTC(),
		Envelope: &telemetry.Envelope{
			NodeId:        f.NodeID,
			ServiceName:   f.Service,
			ProcessId:     f.ProcessID,
			EventSeq:      wrapperspb.UInt64(f.EventSeq),
			ContextId:     f.ContextID,
			Mode:          f.Mode,
			SchemaVersion: f.Schema,
		},
		Attributes: attrs,
	}
}

func convert(t *testing.T, r *otlp.Record) (*xatu.DecoratedEvent, error) {
	t.Helper()

	converters := cl.Converters()
	i := slices.IndexFunc(converters, func(c otlp.Converter) bool {
		return c.EventName == r.EventName && c.SchemaVersion == r.Envelope.GetSchemaVersion()
	})
	require.GreaterOrEqual(t, i, 0, "no converter for %s", r.EventName)

	event := &xatu.DecoratedEvent{
		Event: &xatu.Event{DateTime: timestamppb.New(r.Time), Id: "test"},
		Meta:  &xatu.Meta{Client: &xatu.ClientMeta{Name: "test-sentry"}},
	}

	return event, converters[i].Convert(r, event)
}

func snapshot(t *testing.T, event *xatu.DecoratedEvent) map[string]any {
	t.Helper()

	routes, err := tabledefs.All()
	require.NoError(t, err)

	for _, r := range routes {
		if r.EventNames()[0] != event.GetEvent().GetName() {
			continue
		}

		batch := r.NewBatch()
		require.NoError(t, batch.FlattenTo(event))
		require.Equal(t, 1, batch.Rows())

		for _, col := range batch.Input() {
			require.Equal(t, 1, col.Data.Rows(), col.Name)
		}

		snapper, ok := batch.(route.Snapshotter)
		require.True(t, ok)

		return snapper.Snapshot()[0]
	}

	t.Fatalf("no route for %s", event.GetEvent().GetName())

	return nil
}

func TestLighthouseCapturesConvertToRows(t *testing.T) {
	rows := map[string]map[string]any{}

	for _, f := range captures(t) {
		event, err := convert(t, record(t, f))
		require.NoError(t, err, "%s %d", f.EventName, f.EventSeq)
		require.Equal(t, "OTEL_CL_"+strings.ToUpper(strings.TrimPrefix(f.EventName, "eth.cl.")), event.GetEvent().GetName().String())

		row := snapshot(t, event)
		require.Equal(t, f.ProcessID, row["process_id"])
		require.Equal(t, f.EventSeq, row["event_seq"])
		require.Equal(t, f.ContextID, row["context_id"])
		rows[f.ProcessID+"/"+strconv.FormatUint(f.EventSeq, 10)] = row
	}

	lh := "334a0add-3d28-409d-9eeb-7b1faeb42999/"

	ctx := rows[lh+"1"]
	require.Equal(t, "0x0000000000000000000000000000000000000000000000000000000000000001", ctx["genesis_validators_root"])
	require.Equal(t, uint64(12_000_000_000), ctx["slot_duration_ns"])
	require.Equal(t, "available", ctx["block_receipt_status"])
	require.Equal(t, "not_applicable", ctx["block_execution_validation_status"])
	require.Equal(t, "available", ctx["envelope_execution_validation_status"])
	require.Equal(t, []string{"gossip"}, ctx["envelope_receive_sources"])
	require.Equal(t, uint64(4096), ctx["max_tracked_receipts"])

	envelopePublished := rows[lh+"6"]
	require.Equal(t, uint64(math.MaxUint64), envelopePublished["object_builder_index"])
	require.Nil(t, envelopePublished["object_proposer_index"])
	require.Equal(t, "0x0000000000000000000000000000000000000000000000000000000000000385", envelopePublished["object_beacon_block_root"])
	require.Equal(t, "accepted", envelopePublished["outcome"])

	timedOut := rows[lh+"17"]
	require.Equal(t, "not_observed", timedOut["outcome"])
	require.Nil(t, timedOut["returned_date_time"])
	require.Equal(t, "not_exposed", timedOut["returned_missing"])
	require.Equal(t, "not_exposed", timedOut["object_missing"])
	require.Equal(t, "not_exposed", timedOut["message_missing"])

	decodeError := rows[lh+"11"]
	require.Equal(t, "not_decoded", decodeError["object_missing"])
	require.Equal(t, "0xdead", decodeError["message_gossip_id"])
	require.Nil(t, decodeError["object_slot"])

	blockStage := rows[lh+"30"]
	require.Equal(t, "import", blockStage["stage"])
	require.Nil(t, blockStage["object_beacon_block_root"])
	require.Equal(t, uint64(2), blockStage["object_proposer_index"])

	traffic := rows["bf5c27e3-09f4-43da-b975-96b153d20f72/0"]
	require.Equal(t, []int{0, 1, 2, 3, 4, 5, 6, 7}, traffic["descriptor_id"])
	require.Equal(t, "attestation", first(t, traffic["descriptor_category"]))
	require.Equal(t, "observed", first(t, traffic["descriptor_rx_status"]))
}

func TestRecordTimesAndIdentityAreExact(t *testing.T) {
	f := find(t, processed, 9)
	event, err := convert(t, record(t, f))
	require.NoError(t, err)

	p := event.GetOtelClObjectProcessed()
	terminal, ok := f.Data["terminal"].(map[string]any)
	require.True(t, ok)
	require.Equal(t, terminal["unix_ns"], strconv.FormatUint(p.GetTerminal().GetUnixNs().GetValue(), 10))
	require.Equal(t, terminal["mono_ns"], strconv.FormatUint(p.GetTerminal().GetMonoNs().GetValue(), 10))

	row := snapshot(t, event)
	require.Equal(t, terminal["unix_ns"], fmt.Sprint(row["terminal_date_time"]))
}

func field(d map[string]any, key string) map[string]any {
	m, _ := d[key].(map[string]any)

	return m
}

func list(d map[string]any, key string) []any {
	l, _ := d[key].([]any)

	return l
}

func first(t *testing.T, column any) string {
	t.Helper()

	values, ok := column.([]string)
	require.True(t, ok)
	require.NotEmpty(t, values)

	return values[0]
}

func find(t *testing.T, name string, seq uint64) fixture {
	t.Helper()

	for _, f := range captures(t) {
		if f.EventName == name && f.EventSeq == seq {
			return f
		}
	}

	t.Fatalf("no %s %d", name, seq)

	return fixture{}
}

func TestRejectsInvalidRecords(t *testing.T) {
	const other = "99999999-9999-4999-8999-999999999999"

	cases := []struct {
		name   string
		event  string
		seq    uint64
		mutate func(d map[string]any)
		want   string
	}{
		{"clock of another process", received, 3, func(d map[string]any) {
			field(d, "received")["process_id"] = other
		}, notEmittingProcess},
		{"reference of another process", processed, 5, func(d map[string]any) {
			field(d, "receipt")["process_id"] = other
		}, notEmittingProcess},
		{"context clock of another process", context, 1, func(d map[string]any) {
			field(d, "clock")["source_process_id"] = other
		}, "source_process_id"},
		{"object kind mismatch", published, 2, func(d map[string]any) {
			d["object_kind"] = "execution_payload_envelope"
		}, "differs from object_kind"},
		{"builder index beyond uint64", published, 6, func(d map[string]any) {
			field(d, "object")["builder_index"] = "18446744073709551616"
		}, "exceeds uint64"},
		{"numeric builder index", published, 6, func(d map[string]any) {
			field(d, "object")["builder_index"] = json.Number("1")
		}, "want a string"},
		{"accepted without a result", published, 2, func(d map[string]any) {
			d["returned"] = map[string]any{"missing": "not_exposed"}
		}, "invoked and returned"},
		{"relay with origin evidence", published, 15, func(d map[string]any) {
			d["origin"] = map[string]any{"basis": "local_duty", "reference": "duty-1"}
		}, "only an originator"},
		{"reversed monotonic boundaries", processed, 5, func(d map[string]any) {
			field(d, "admitted")["mono_ns"] = "999999999999999"
		}, "out of order"},
		{"decode failure claims an object", processed, 11, func(d map[string]any) {
			d["object"] = find(t, processed, 5).Data["object"]
		}, "no decoded object"},
		{"block claims execution status", processed, 5, func(d map[string]any) {
			field(d, "readiness")["execution_status"] = "valid"
		}, "not applicable to blocks"},
		{"block execution stage", stage, 30, func(d map[string]any) {
			d["stage"] = "execution"
		}, "only have an import stage"},
		{"invalid stage reason", stage, 25, func(d map[string]any) {
			d["reason"] = "timeout"
		}, "for this outcome"},
		{unknownField, received, 3, func(d map[string]any) {
			d["peer_id"] = "peer"
		}, unknownField},
		{"zero clock resolution", context, 1, func(d map[string]any) {
			field(d, "clock")["wall_resolution_ns"] = "0"
		}, "must be positive"},
		{"duplicate coverage kind", context, 1, func(d map[string]any) {
			coverage := list(d, "coverage")
			d["coverage"] = []any{coverage[0], coverage[0]}
		}, "duplicate object_kind"},
		{"replay labeled production", received, 3, func(d map[string]any) {
			d["source"] = "replay"
		}, "mode replay"},
		{"duplicate traffic descriptor", trafficContext, 1, func(d map[string]any) {
			descriptor, _ := list(d, "descriptors")[1].(map[string]any)
			descriptor["category"] = "attestation"
		}, "duplicate descriptor"},
		{"traffic bucket fields are gone", trafficContext, 1, func(d map[string]any) {
			d["bucket_ns"] = "100000000"
		}, unknownField},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := find(t, tc.event, tc.seq)
			tc.mutate(f.Data)

			_, err := convert(t, record(t, f))
			require.ErrorContains(t, err, tc.want)
		})
	}

	t.Run("record time is not the occurrence", func(t *testing.T) {
		r := record(t, find(t, received, 3))
		r.Time = r.Time.Add(time.Millisecond)

		_, err := convert(t, r)
		require.ErrorContains(t, err, "occurrence time")
	})

	t.Run("missing error.type", func(t *testing.T) {
		r := record(t, find(t, published, 15))
		r.Attributes = r.Attributes[:len(r.Attributes)-1]

		_, err := convert(t, r)
		require.ErrorContains(t, err, "error.type")
	})

	t.Run("pq attribute on a cl record", func(t *testing.T) {
		r := record(t, find(t, received, 3))
		r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: "pq.topic", Value: anyValue(t, "x")})

		_, err := convert(t, r)
		require.ErrorContains(t, err, "pq attribute")
	})

	t.Run("traffic attribute on an object record", func(t *testing.T) {
		r := record(t, find(t, received, 3))
		r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: "eth.cl.traffic.network", Value: anyValue(t, "x")})

		_, err := convert(t, r)
		require.ErrorContains(t, err, "namespace")
	})
}

func TestWire04CLAndTrafficContext(t *testing.T) {
	for _, f := range append(captures(t), load(t, "testdata/lighthouse-04.json")...) {
		f.Schema = cl.SchemaVersion04
		event, err := convert(t, record(t, f))
		require.NoError(t, err)
		require.NotNil(t, event)
	}
}
