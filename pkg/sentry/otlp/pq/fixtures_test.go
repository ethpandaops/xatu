package pq_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
	"testing"

	"github.com/stretchr/testify/require"
	collectorlogs "go.opentelemetry.io/proto/otlp/collector/logs/v1"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	logsv1 "go.opentelemetry.io/proto/otlp/logs/v1"
	resourcev1 "go.opentelemetry.io/proto/otlp/resource/v1"
)

type fixture struct {
	name   string
	raw    json.RawMessage
	record map[string]any
	data   []member
}

type member struct {
	key   string
	value any
}

func loadFixtures(t *testing.T) []fixture {
	t.Helper()

	var fixtures []fixture

	add := func(name string, raw json.RawMessage) {
		var record map[string]any

		decoder := json.NewDecoder(bytes.NewReader(raw))
		decoder.UseNumber()
		require.NoError(t, decoder.Decode(&record))

		var envelope struct {
			Data json.RawMessage `json:"data"`
		}

		require.NoError(t, json.Unmarshal(raw, &envelope))

		data, ok := orderedJSON(t, envelope.Data).([]member)
		require.True(t, ok, "%s: data is not an object", name)

		fixtures = append(fixtures, fixture{name: name, raw: raw, record: record, data: data})
	}

	var examples []json.RawMessage

	readJSON(t, "testdata/examples.json", &examples)

	for i, raw := range examples {
		add(fmt.Sprintf("examples[%d]", i), raw)
	}

	var shapes struct {
		Valid []struct {
			Name   string          `json:"name"`
			Record json.RawMessage `json:"record"`
		} `json:"valid"`
	}

	readJSON(t, "testdata/conformance-shapes.json", &shapes)

	for _, v := range shapes.Valid {
		add("shapes/"+v.Name, v.Record)
	}

	var metadata struct {
		Valid []struct {
			Name   string          `json:"name"`
			Record json.RawMessage `json:"record"`
		} `json:"valid"`
		ValidSequences []struct {
			Name    string            `json:"name"`
			Records []json.RawMessage `json:"records"`
		} `json:"valid_sequences"` //nolint:tagliatelle // field name of the external fixture
	}

	readJSON(t, "testdata/conformance-metadata.json", &metadata)

	for _, v := range metadata.Valid {
		add("metadata/"+v.Name, v.Record)
	}

	for _, s := range metadata.ValidSequences {
		for i, raw := range s.Records {
			add(fmt.Sprintf("metadata/%s[%d]", s.Name, i), raw)
		}
	}

	return fixtures
}

func readJSON(t *testing.T, path string, v any) {
	t.Helper()

	data, err := os.ReadFile(path)
	require.NoError(t, err)
	require.NoError(t, json.Unmarshal(data, v))
}

func orderedJSON(t *testing.T, raw json.RawMessage) any {
	t.Helper()

	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()

	var parse func() any

	parse = func() any {
		tok, err := decoder.Token()
		require.NoError(t, err)

		switch tok := tok.(type) {
		case json.Delim:
			switch tok {
			case '{':
				var members []member

				for decoder.More() {
					tok, err := decoder.Token()
					require.NoError(t, err)

					key, ok := tok.(string)
					require.True(t, ok, "object key %v", tok)

					members = append(members, member{key: key, value: parse()})
				}

				_, err := decoder.Token()
				require.NoError(t, err)

				if members == nil {
					members = []member{}
				}

				return members
			case '[':
				values := []any{}

				for decoder.More() {
					values = append(values, parse())
				}

				_, err := decoder.Token()
				require.NoError(t, err)

				return values
			}
		case json.Number, string, bool:
			return tok
		}

		t.Fatalf("unexpected JSON token %v", tok)

		return nil
	}

	v := parse()

	_, err := decoder.Token()
	require.ErrorIs(t, err, io.EOF)

	return v
}

func anyValue(t *testing.T, v any) *commonv1.AnyValue {
	t.Helper()

	switch v := v.(type) {
	case string:
		return &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: v}}
	case bool:
		return &commonv1.AnyValue{Value: &commonv1.AnyValue_BoolValue{BoolValue: v}}
	case json.Number:
		n, err := strconv.ParseInt(v.String(), 10, 64)
		require.NoError(t, err, "fixtures carry only integer numbers")

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_IntValue{IntValue: n}}
	case []any:
		values := make([]*commonv1.AnyValue, len(v))
		for i, e := range v {
			values[i] = anyValue(t, e)
		}

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_ArrayValue{ArrayValue: &commonv1.ArrayValue{Values: values}}}
	case []member:
		kvs := make([]*commonv1.KeyValue, len(v))
		for i, m := range v {
			kvs[i] = &commonv1.KeyValue{Key: m.key, Value: anyValue(t, m.value)}
		}

		return &commonv1.AnyValue{Value: &commonv1.AnyValue_KvlistValue{KvlistValue: &commonv1.KeyValueList{Values: kvs}}}
	}

	t.Fatalf("unexpected value %T", v)

	return nil
}

func stringAttr(key, value string) *commonv1.KeyValue {
	return &commonv1.KeyValue{Key: key, Value: &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: value}}}
}

func logRecord(t *testing.T, f fixture) *logsv1.LogRecord {
	t.Helper()

	ts, err := strconv.ParseUint(f.str(t, "timestamp_unix_ns"), 10, 64)
	require.NoError(t, err)

	seqNumber, ok := f.record["event_seq"].(json.Number)
	require.True(t, ok)

	seq, err := seqNumber.Int64()
	require.NoError(t, err)

	record := &logsv1.LogRecord{
		EventName:      f.str(t, "event_name"),
		TimeUnixNano:   ts,
		SeverityNumber: logsv1.SeverityNumber_SEVERITY_NUMBER_INFO,
		Attributes: []*commonv1.KeyValue{
			stringAttr("eth.telemetry.schema_version", f.str(t, "schema_version")),
			stringAttr("eth.telemetry.context_id", f.str(t, "context_id")),
			stringAttr("eth.telemetry.mode", f.str(t, "mode")),
			{Key: "eth.telemetry.event_seq", Value: &commonv1.AnyValue{Value: &commonv1.AnyValue_IntValue{IntValue: seq}}},
		},
	}

	prefix := "pq."
	if strings.HasPrefix(record.GetEventName(), "eth.cl.") {
		prefix = "eth.cl."
	}

	for _, m := range f.data {
		record.Attributes = append(record.Attributes, &commonv1.KeyValue{Key: prefix + m.key, Value: anyValue(t, m.value)})
	}

	if errorType := errorType(f.record); errorType != "" {
		record.Attributes = append(record.Attributes, stringAttr("error.type", errorType))
	}

	return record
}

func (f fixture) str(t *testing.T, key string) string {
	t.Helper()

	s, ok := f.record[key].(string)
	require.True(t, ok, "%s: %s is not a string", f.name, key)

	return s
}

var failureOutcomes = map[string]bool{
	"eth.cl.object_published/failed":       true,
	"eth.cl.object_published/not_observed": true,
	"eth.cl.object_stage/invalid":          true,
	"eth.cl.object_stage/error":            true,
	"eth.cl.object_stage/cancelled":        true,
	"eth.cl.object_processed/rejected":     true,
	"eth.cl.object_processed/decode_error": true,
	"eth.cl.object_processed/error":        true,
	"eth.cl.object_processed/dropped":      true,
	"eth.cl.object_processed/expired":      true,
	"eth.cl.object_processed/cancelled":    true,

	"pq.aggregate_processed/rejected":       true,
	"pq.aggregate_processed/error":          true,
	"pq.aggregate_processed/dropped":        true,
	"pq.aggregate_processed/expired":        true,
	"pq.aggregate_processed/cancelled":      true,
	"pq.aggregate_published/failed":         true,
	"pq.validation_batch/failed":            true,
	"pq.validation_batch/cancelled":         true,
	"pq.operation_completed/failed":         true,
	"pq.operation_completed/expired":        true,
	"pq.operation_completed/cancelled":      true,
	"pq.operation_completed/discarded_late": true,
	"pq.duty_completed/failed":              true,
	"pq.duty_completed/unavailable":         true,
	"pq.duty_completed/missed_deadline":     true,
}

func errorType(record map[string]any) string {
	eventName, _ := record["event_name"].(string)
	data, _ := record["data"].(map[string]any)
	reason, _ := data["reason"].(string)

	outcome, _ := data["outcome"].(string)
	if eventName == "pq.aggregate_processed" {
		outcome, _ = data["validation_outcome"].(string)
	}

	if !failureOutcomes[eventName+"/"+outcome] {
		return ""
	}

	if reason != "" && reason != "none" {
		return reason
	}

	return outcome
}

func resource(nodeID, serviceName, processID string) *resourcev1.Resource {
	return &resourcev1.Resource{Attributes: []*commonv1.KeyValue{
		stringAttr("eth.node.id", nodeID),
		stringAttr("service.name", serviceName),
		stringAttr("service.instance.id", processID),
		stringAttr("telemetry.sdk.language", "rust"),
	}}
}

func exportRequest(t *testing.T, fixtures []fixture) (*collectorlogs.ExportLogsServiceRequest, []fixture) {
	t.Helper()

	req := &collectorlogs.ExportLogsServiceRequest{}
	byResource := map[string]*logsv1.ScopeLogs{}
	grouped := map[string][]fixture{}

	for _, f := range fixtures {
		nodeID, _ := f.record["node_id"].(string)
		serviceName, _ := f.record["service_name"].(string)
		processID, _ := f.record["process_id"].(string)
		key := nodeID + "/" + serviceName + "/" + processID

		scope, ok := byResource[key]
		if !ok {
			scope = &logsv1.ScopeLogs{Scope: &commonv1.InstrumentationScope{Name: "lighthouse.eth.telemetry", Version: "test"}}
			byResource[key] = scope
			req.ResourceLogs = append(req.ResourceLogs, &logsv1.ResourceLogs{
				Resource:  resource(nodeID, serviceName, processID),
				ScopeLogs: []*logsv1.ScopeLogs{scope},
			})
		}

		scope.LogRecords = append(scope.LogRecords, logRecord(t, f))
		grouped[key] = append(grouped[key], f)
	}

	var ordered []fixture

	for _, resourceLogs := range req.GetResourceLogs() {
		attrs := resourceLogs.GetResource().GetAttributes()
		ordered = append(ordered, grouped[attrs[0].GetValue().GetStringValue()+"/"+attrs[1].GetValue().GetStringValue()+"/"+attrs[2].GetValue().GetStringValue()]...)
	}

	return req, ordered
}
