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

	crossClientConformance = "testdata/cross-client-conformance-05.json"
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

	files := []string{
		"testdata/conformance-05.json",
		"testdata/bandwidth-conformance-05.json",
		crossClientConformance,
	}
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

func TestStageInvalidObjectErrorRequiresWire05(t *testing.T) {
	var cases conformance05

	decodeFile(t, crossClientConformance, &cases)

	checked := 0

	for _, candidate := range cases.Valid {
		f := candidate.Record
		if f.EventName != stage || f.Data[outcomeKey] != errorOutcome || f.Data[reasonKey] != "invalid_object" {
			continue
		}

		t.Run(candidate.Name, func(t *testing.T) {
			f.Schema = cl.SchemaVersion04
			_, err := convert(t, record(t, f))
			require.ErrorContains(t, err, "invalid_object")
		})

		checked++
	}

	require.Equal(t, 2, checked, "cover both import and data availability")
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

const (
	submittedKey          = "submitted"
	admissionKey          = "admission"
	decodeStartedKey      = "decode_started"
	decodeFinishedKey     = "decode_finished"
	validationStartedKey  = "validation_started"
	validationFinishedKey = "validation_finished"
	outcomeKey            = "outcome"
	reasonKey             = "reason"
	atKey                 = "at"
	processIDKey          = "process_id"
	unixNsKey             = "unix_ns"
	monoNsKey             = "mono_ns"
	acceptedName          = "accepted"
	unknownName           = "unknown"
	noneName              = "none"
	notReachedName        = "not_reached"
	notExposedName        = "not_exposed"

	// Records of testdata/lifecycle-05.json, with their monotonic times in ms.
	// Queue before decode: submitted 1010, admission 1015, decode 1020..1025,
	// validation 1030..1040, closed 1050.
	queueThenDecode = "deferred_attempt"
	// Decode before queue: decode 1320..1325, submitted 1327, admission 1328,
	// validation 1330..1340, closed 1350.
	decodeThenQueue = "invalid_attempt"
	// Refusal after decode: decode 1501..1506, submitted 1510, refused 1511,
	// closed 1512.
	refusedAfterDecode = "queue_full_attempt"
	// Decode failure before submission: decode 1420..1427, closed 1430.
	decodeFailedUnsubmitted = "decode_error_attempt"
)

// lifecycle05 returns a fresh copy of one processing summary of
// testdata/lifecycle-05.json.
func lifecycle05(t *testing.T, key string) fixture {
	t.Helper()

	var lifecycle map[string]fixture

	decodeFile(t, "testdata/lifecycle-05.json", &lifecycle)

	f, ok := lifecycle[key]
	require.True(t, ok, key)
	require.Equal(t, processed, f.EventName, key)

	return f
}

// boundary returns the object holding the processing point key and the name
// of the point within it.
func boundary(f fixture, key string) (holder map[string]any, name string) {
	if key == admissionKey {
		return field(f.Data, admissionKey), atKey
	}

	return f.Data, key
}

func missingPoint(reason string) map[string]any { return map[string]any{missingKey: reason} }

// stamp sets the processing point key to mono on the clock of the fixture,
// whose wall and monotonic clocks differ by the offset of its closure.
func stamp(t *testing.T, f fixture, key string, mono int64) {
	t.Helper()

	closed := field(field(f.Data, "closed"), atKey)

	var unix, base int64

	_, err := fmt.Sscan(fmt.Sprint(closed[unixNsKey]), &unix)
	require.NoError(t, err)

	_, err = fmt.Sscan(fmt.Sprint(closed[monoNsKey]), &base)
	require.NoError(t, err)

	holder, name := boundary(f, key)
	holder[name] = map[string]any{
		processIDKey: f.ProcessID,
		unixNsKey:    fmt.Sprint(unix - base + mono),
		monoNsKey:    fmt.Sprint(mono),
	}
}

func unstamp(f fixture, key, reason string) {
	holder, name := boundary(f, key)
	holder[name] = missingPoint(reason)
}

type processedCase struct {
	name   string
	base   string
	mutate func(t *testing.T, f fixture)
	want   string
}

func runProcessed(t *testing.T, cases []processedCase) {
	t.Helper()

	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			f := lifecycle05(t, c.base)
			if c.mutate != nil {
				c.mutate(t, f)
			}

			event, err := convert(t, record05(t, f))
			if c.want != "" {
				require.ErrorContains(t, err, c.want)

				return
			}

			require.NoError(t, err)
			requireStored(t, f, snapshot(t, event), nil, f.Data)
		})
	}
}

// Decode may precede submission or follow admission. The queue chain
// ends in validation, and decode can finish any time up to disposition.
func TestWire05ProcessedAcceptsDecodeOnEitherSideOfTheQueue(t *testing.T) {
	runProcessed(t, []processedCase{
		{name: "queue before decode", base: queueThenDecode},
		{name: "decode before queue", base: decodeThenQueue},
		{name: "refused submission after a successful decode", base: refusedAfterDecode},
		{name: "decode failure before submission", base: decodeFailedUnsubmitted},
		{name: "decode finishing while admission is pending", base: decodeThenQueue, mutate: func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, submittedKey, 1_319_999_999)
		}},
		{name: "decode before queue with an unknown admission", base: decodeThenQueue, mutate: func(_ *testing.T, f fixture) {
			f.Data[admissionKey] = map[string]any{outcomeKey: unknownName}
			f.Data[outcomeKey], f.Data[reasonKey] = acceptedName, noneName
		}},
		{name: "decode before queue with an unexposed admission time", base: decodeThenQueue, mutate: func(_ *testing.T, f fixture) {
			unstamp(f, admissionKey, notExposedName)
			f.Data[outcomeKey], f.Data[reasonKey] = acceptedName, noneName
		}},
	})
}

func TestWire05ProcessedRejectsImpossibleOrders(t *testing.T) {
	const outOfOrder = "monotonic boundaries are out of order"

	points := []string{submittedKey, admissionKey, decodeStartedKey, decodeFinishedKey, validationStartedKey, validationFinishedKey}

	cases := make([]processedCase, 0, 8+2*len(points))
	cases = append(cases, []processedCase{
		{"decode finished before it started", decodeThenQueue, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, decodeStartedKey, 1_325_000_001)
		}, outOfOrder},
		{"failed decode finished before it started", decodeFailedUnsubmitted, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, decodeStartedKey, 1_427_000_001)
		}, outOfOrder},
		{"admission before submission", decodeThenQueue, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, admissionKey, 1_326_999_999)
		}, outOfOrder},
		{"refusal before submission", refusedAfterDecode, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, admissionKey, 1_509_999_999)
		}, outOfOrder},
		{"validation before admission", decodeThenQueue, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, validationStartedKey, 1_327_999_999)
		}, outOfOrder},
		{"validation before submission", decodeThenQueue, func(t *testing.T, f fixture) {
			t.Helper()
			unstamp(f, admissionKey, notExposedName)
			stamp(t, f, validationStartedKey, 1_326_999_999)
		}, outOfOrder},
		{"validation finished before decode with an unexposed start", queueThenDecode, func(t *testing.T, f fixture) {
			t.Helper()
			unstamp(f, validationStartedKey, notExposedName)
			stamp(t, f, validationFinishedKey, 1_024_999_999)
		}, outOfOrder},
		{"validation finished before it started", decodeThenQueue, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, validationFinishedKey, 1_329_999_999)
		}, outOfOrder},
	}...)

	sparse := func(t *testing.T, f fixture) {
		t.Helper()

		for _, key := range points {
			unstamp(f, key, notExposedName)
		}
	}

	for _, key := range points {
		cases = append(cases,
			processedCase{key + " after closure", decodeThenQueue, func(t *testing.T, f fixture) {
				t.Helper()
				sparse(t, f)
				stamp(t, f, key, 1_350_000_001)
			}, outOfOrder},
			processedCase{key + " on the clock of another process", decodeThenQueue, func(t *testing.T, f fixture) {
				t.Helper()

				holder, name := boundary(f, key)
				field(holder, name)[processIDKey] = "99999999-9999-4999-8999-999999999999"
			}, notEmittingProcess},
		)
	}

	runProcessed(t, cases)
}

func TestWire05ProcessedKeepsQueueAndDecodeDependencies(t *testing.T) {
	const (
		unreached  = "an unreached submission has no admission"
		untimed    = "an admission decision has a submission time or not_exposed"
		refused    = "a refused submission resolves without reaching validation"
		incomplete = "a decode failure must preserve the started validation operation"
		unadmitted = "executed work was admitted"
	)

	runProcessed(t, []processedCase{
		{"decode failure with an unreached submission and unknown admission", decodeFailedUnsubmitted, func(_ *testing.T, f fixture) {
			f.Data[admissionKey] = map[string]any{outcomeKey: unknownName}
		}, unreached},
		{"refusal of an unreached submission", refusedAfterDecode, func(_ *testing.T, f fixture) {
			unstamp(f, submittedKey, notReachedName)
		}, untimed},
		{"refused submission that starts validation", refusedAfterDecode, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, validationStartedKey, 1_511_500_000)
		}, refused},
		{"refused submission with an unexposed validation finish", refusedAfterDecode, func(_ *testing.T, f fixture) {
			unstamp(f, validationFinishedKey, notExposedName)
		}, refused},
		{"submitted decode failure with a start and unreached validation finish", decodeFailedUnsubmitted, func(t *testing.T, f fixture) {
			t.Helper()
			stamp(t, f, submittedKey, 1_419_999_999)
			f.Data[admissionKey] = map[string]any{outcomeKey: acceptedName, atKey: missingPoint(notExposedName)}
			stamp(t, f, validationStartedKey, 1_427_000_000)
		}, incomplete},
		{"decode failure with an unexposed validation start and unreached finish", decodeFailedUnsubmitted, func(_ *testing.T, f fixture) {
			unstamp(f, validationStartedKey, notExposedName)
		}, incomplete},
		{"decode failure with an unreached validation start and unexposed finish", decodeFailedUnsubmitted, func(_ *testing.T, f fixture) {
			unstamp(f, validationFinishedKey, notExposedName)
		}, "validation finished without starting"},
		{"validation without a submission", decodeThenQueue, func(_ *testing.T, f fixture) {
			unstamp(f, submittedKey, notReachedName)
			f.Data[admissionKey] = map[string]any{outcomeKey: notReachedName}
		}, unadmitted},
	})
}
