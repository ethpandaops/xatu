package cl_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/stretchr/testify/require"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
)

const (
	publication   = "eth.cl.object_publication"
	missingKey    = "missing"
	errorTypeAttr = "error.type"
	errorOutcome  = "error"
	cancelledName = "cancelled"
	rejectedName  = "rejected"
)

type namedFixture struct {
	Name   string  `json:"name"`
	Record fixture `json:"record"`
}

//nolint:tagliatelle // field names of the external fixture
type conformance05 struct {
	Valid            []namedFixture                `json:"valid"`
	Invalid          []namedFixture                `json:"invalid"`
	ValidSequences   []struct{ Records []fixture } `json:"valid_sequences"`
	InvalidSequences []struct{ Records []fixture } `json:"invalid_sequences"`
}

func decodeFile(t *testing.T, path string, v any) {
	t.Helper()

	raw, err := os.ReadFile(path)
	require.NoError(t, err)

	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	require.NoError(t, decoder.Decode(v))
}

func conformances05(t *testing.T) []conformance05 {
	t.Helper()

	files := []string{"testdata/conformance-05.json", "testdata/bandwidth-conformance-05.json"}
	out := make([]conformance05, len(files))

	for i, file := range files {
		decodeFile(t, file, &out[i])
	}

	return out
}

func valid05(t *testing.T) []fixture {
	t.Helper()

	records := append(append(load(t, "testdata/examples-05.json"), load(t, "testdata/readiness-05.json")...), load(t, "testdata/bandwidth-examples-05.json")...)

	var lifecycle map[string]fixture

	decodeFile(t, "testdata/lifecycle-05.json", &lifecycle)

	for _, key := range slices.Sorted(func(yield func(string) bool) {
		for k := range lifecycle {
			if !yield(k) {
				return
			}
		}
	}) {
		records = append(records, lifecycle[key])
	}

	for _, c := range conformances05(t) {
		for _, v := range c.Valid {
			records = append(records, v.Record)
		}

		for _, s := range append(c.ValidSequences, c.InvalidSequences...) {
			records = append(records, s.Records...)
		}
	}

	return records
}

var failures05 = map[string][]string{
	processed: {rejectedName, errorOutcome, "dropped", "decode_error"},
	stage:     {"invalid", errorOutcome},
}

func errorType05(f fixture) string {
	outcomeOf := func(d map[string]any, outcome, reason string, failures []string) string {
		o, _ := d[outcome].(string)
		if !slices.Contains(failures, o) {
			return ""
		}

		if r, _ := d[reason].(string); r != "" && r != "none" {
			return r
		}

		return o
	}

	switch f.EventName {
	case publication:
		return outcomeOf(field(f.Data, "result"), "outcome", "reason", []string{"failed"})
	case processed:
		if t := outcomeOf(f.Data, "outcome", "reason", failures05[processed]); t != "" {
			return t
		}

		return outcomeOf(field(f.Data, "admission"), "outcome", "reason", []string{rejectedName})
	}

	return outcomeOf(f.Data, "outcome", "reason", failures05[f.EventName])
}

func record05(t *testing.T, f fixture) *otlp.Record {
	t.Helper()

	r := record(t, f)
	kept := r.Attributes[:0]

	for _, kv := range r.Attributes {
		if kv.GetKey() != errorTypeAttr {
			kept = append(kept, kv)
		}
	}

	r.Attributes = kept
	if e := errorType05(f); e != "" {
		r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: errorTypeAttr, Value: anyValue(t, e)})
	}

	return r
}

func TestWire05ValidFixturesConvertExactly(t *testing.T) {
	records := valid05(t)
	require.Greater(t, len(records), 60)

	names := map[string]int{}

	for _, f := range records {
		require.Equal(t, cl.SchemaVersion05, f.Schema)

		event, err := convert(t, record05(t, f))
		require.NoError(t, err, "%s %s %d", f.EventName, f.ProcessID, f.EventSeq)
		require.Equal(t, "OTEL_CL_"+strings.ToUpper(strings.TrimPrefix(f.EventName, "eth.cl.")), event.GetEvent().GetName().String())

		row := snapshot(t, event)
		require.Equal(t, f.ProcessID, row["process_id"])
		require.Equal(t, f.EventSeq, row["event_seq"])
		require.Equal(t, f.Schema, row["schema_version"])
		requireStored(t, f, row, nil, f.Data)

		names[f.EventName]++
	}

	for _, name := range []string{context, publication, received, processed, stage, trafficContext} {
		require.Positive(t, names[name], name)
	}
}

func TestWire05InvalidFixturesAreRejected(t *testing.T) {
	for _, c := range conformances05(t) {
		for _, invalid := range c.Invalid {
			t.Run(invalid.Name, func(t *testing.T) {
				f := invalid.Record
				if !slices.ContainsFunc(cl.Converters(), func(c otlp.Converter) bool { return c.EventName == f.EventName }) {
					require.Equal(t, "eth.cl.packet_sent", f.EventName, "only the unknown event lacks a converter")

					return
				}

				_, err := convert(t, record05(t, f))
				require.Error(t, err)
			})
		}
	}
}

func TestWire05ErrorTypeFollowsTheResult(t *testing.T) {
	for _, f := range valid05(t) {
		if e := errorType05(f); e == "" {
			continue
		}

		r := record05(t, f)
		r.Attributes = r.Attributes[:len(r.Attributes)-1]

		_, err := convert(t, r)
		require.ErrorContains(t, err, errorTypeAttr, "%s %d", f.EventName, f.EventSeq)
	}

	for _, f := range load(t, "testdata/readiness-05.json") {
		if f.EventName != stage || f.Data["outcome"] != cancelledName {
			continue
		}

		r := record05(t, f)
		r.Attributes = append(r.Attributes, &commonv1.KeyValue{Key: errorTypeAttr, Value: anyValue(t, cancelledName)})

		_, err := convert(t, r)
		require.ErrorContains(t, err, errorTypeAttr, "cancellation is not a failure in wire 0.5")
	}
}

func TestWire05RenamesAreVersioned(t *testing.T) {
	f := load(t, "testdata/examples-05.json")[slices.IndexFunc(load(t, "testdata/examples-05.json"), func(f fixture) bool { return f.EventName == publication })]

	for _, c := range cl.Converters() {
		if c.EventName == publication {
			require.Equal(t, cl.SchemaVersion05, c.SchemaVersion)
		}

		if c.EventName == published {
			require.NotEqual(t, cl.SchemaVersion05, c.SchemaVersion)
		}
	}

	f.EventName = published

	require.False(t, slices.ContainsFunc(cl.Converters(), func(c otlp.Converter) bool {
		return c.EventName == f.EventName && c.SchemaVersion == f.Schema
	}))
}

func requireStored(t *testing.T, f fixture, row map[string]any, path []string, v any) {
	t.Helper()

	col := column(path)
	where := fmt.Sprintf("%s %d %s", f.EventName, f.EventSeq, strings.Join(path, "."))

	switch v := v.(type) {
	case map[string]any:
		if m, ok := v[missingKey]; ok && len(v) == 1 {
			if _, has := row[col+"_missing"]; has {
				require.Equal(t, m, row[col+"_missing"], where)
			} else {
				require.Nil(t, row[col], where)
			}

			return
		}

		if _, ok := v["unix_ns"]; ok {
			require.Equal(t, f.ProcessID, v["process_id"], where)
			require.Equal(t, v["unix_ns"], fmt.Sprint(row[col+"_date_time"]), where)
			require.Equal(t, v["mono_ns"], fmt.Sprint(row[col+"_mono_ns"]), where)

			return
		}

		if id, ok := v["id"]; ok && len(v) == 2 {
			require.Equal(t, f.ProcessID, v["process_id"], where)

			if !strings.HasSuffix(col, "_id") {
				col += "_id"
			}

			require.Equal(t, id, row[col], where)

			return
		}

		for k, child := range v {
			if k == "source_process_id" {
				require.Equal(t, f.ProcessID, child, where)

				continue
			}

			if k == "kind" || k == "object_kind" && len(path) > 0 {
				continue
			}

			requireStored(t, f, row, append(append([]string{}, path...), k), child)
		}
	case []any:
		if len(path) > 0 && path[0] == "coverage" {
			for _, c := range v {
				cov, _ := c.(map[string]any)
				prefix := map[any]string{"beacon_block": "block", "execution_payload_envelope": "envelope"}[cov["object_kind"]]
				requireStored(t, f, row, []string{prefix}, cov)
			}

			return
		}

		if len(path) > 0 && path[0] == "descriptors" {
			for i, d := range v {
				for _, leaf := range flatten(nil, d) {
					got := reflectIndex(t, row["descriptor_"+strings.Join(leaf.path, "_")], i)
					require.Equal(t, fmt.Sprint(leaf.value), got, where)
				}
			}

			return
		}

		require.Equal(t, fmt.Sprint(v), fmt.Sprint(row[col]), where)
	default:
		got := row[col]

		switch col {
		case "genesis_time_unix_seconds", "genesis_time_unix_ns":
			got = row["genesis_date_time"]
		}

		require.Equal(t, fmt.Sprint(v), fmt.Sprint(got), where)
	}
}

func column(path []string) string {
	parts := make([]string, 0, len(path))

	for i, p := range path {
		switch {
		case p == "chain" || p == "clock" || p == "limits" || p == "hooks" || p == "at":
		case p == "readiness_gaps":
			parts = append(parts, "readiness_gap")
		case i == 0 && p == "stage_id":
			parts = append(parts, "stage_id")
		default:
			parts = append(parts, p)
		}
	}

	return strings.Join(parts, "_")
}

type leaf struct {
	path  []string
	value any
}

func flatten(path []string, v any) []leaf {
	m, ok := v.(map[string]any)
	if !ok {
		return []leaf{{path, v}}
	}

	var out []leaf
	for k, child := range m {
		out = append(out, flatten(append(append([]string{}, path...), k), child)...)
	}

	return out
}

func reflectIndex(t *testing.T, column any, i int) string {
	t.Helper()

	values := reflect.ValueOf(column)
	require.Equal(t, reflect.Slice, values.Kind(), "%v", column)
	require.Less(t, i, values.Len(), "%v", column)

	return fmt.Sprint(values.Index(i).Interface())
}
