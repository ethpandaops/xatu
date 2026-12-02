package pq_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"testing"

	logsv1 "go.opentelemetry.io/proto/otlp/logs/v1"
	"google.golang.org/protobuf/proto"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
	"github.com/stretchr/testify/require"
)

// Reuse the same real HTTP/gRPC receiver harness for mixed-family requests.
func clFixtures(t *testing.T) []fixture {
	t.Helper()

	return timingFixtures(t, false)
}

func timingFixtures(t *testing.T, includePQ bool) []fixture {
	t.Helper()

	out := []fixture{}
	add := func(name string, raw json.RawMessage) {
		var record map[string]any

		d := json.NewDecoder(bytes.NewReader(raw))
		d.UseNumber()
		require.NoError(t, d.Decode(&record))

		var data struct {
			Data json.RawMessage `json:"data"`
		}
		require.NoError(t, json.Unmarshal(raw, &data))
		members, ok := orderedJSON(t, data.Data).([]member)
		require.True(t, ok)

		out = append(out, fixture{name: name, raw: raw, record: record, data: members})
	}

	files := []string{"examples.json", "lighthouse-recorder.json", "readiness.json"}
	if includePQ {
		files = append(files, "lighthouse-pq-recorder.json")
	}

	for _, file := range files {
		var records []json.RawMessage
		readJSON(t, "../cl/testdata/"+file, &records)

		for i, raw := range records {
			add(fmt.Sprintf("%s/%d", file, i), raw)
		}

		if file == "readiness.json" {
			var record map[string]any

			decoder := json.NewDecoder(bytes.NewReader(records[len(records)-1]))
			decoder.UseNumber()
			require.NoError(t, decoder.Decode(&record))
			data, ok := record["data"].(map[string]any)
			require.True(t, ok)
			object, ok := data["object"].(map[string]any)
			require.True(t, ok)

			object["builder_index"] = "18446744073709551615"
			observed, ok := data["observed"].(map[string]any)
			require.True(t, ok)

			observed["mono_ns"] = "0"
			observed["unix_ns"] = "1796083200123456789"
			record["timestamp_unix_ns"] = observed["unix_ns"]
			record["event_seq"] = json.Number("100001")
			id, ok := data["stage_id"].(map[string]any)
			require.True(t, ok)

			id["id"] = "stage-exact-sentinel"
			raw, err := json.Marshal(record)
			require.NoError(t, err)
			add("stage-sentinel-nanosecond-zero", raw)
		}
	}

	var shapes struct {
		Valid []struct {
			Name   string          `json:"name"`
			Record json.RawMessage `json:"record"`
		} `json:"valid"`
	}
	readJSON(t, "../cl/testdata/conformance.json", &shapes)

	for _, c := range shapes.Valid {
		add(c.Name, c.Record)
	}

	return out
}
func TestCLMixedFamilyPipeline(t *testing.T) {
	fixtures := append(timingFixtures(t, true), loadFixtures(t)[:1]...)
	h := startReceiver(t)

	request, ordered := exportRequest(t, fixtures)
	for _, transport := range []string{grpcTransport, httpTransport} {
		t.Run(transport, func(t *testing.T) {
			if transport == grpcTransport {
				response, err := h.exportGRPC(t, request)
				require.NoError(t, err)
				require.Nil(t, response.GetPartialSuccess())
			} else {
				code, response := h.exportHTTP(t, request)
				require.Equal(t, 200, code)
				require.Nil(t, response.GetPartialSuccess())
			}

			events := h.takeEvents()
			require.Len(t, events, len(ordered))

			for i, event := range events {
				if _, name := cl.Payload(event); name == "" {
					continue
				}

				record, err := cl.DecodeEvent(event)
				require.NoError(t, err)
				require.Equal(t, ordered[i].record, record)
				_, batch := flatten(t, event)
				snap := snapshotRow(t, batch)
				require.Equal(t, record["process_id"], snap["process_id"])

				var stored map[string]any

				canonical, ok := snap["canonical_record_json"].(string)
				require.True(t, ok)

				d := json.NewDecoder(bytes.NewBufferString(canonical))
				d.UseNumber()
				require.NoError(t, d.Decode(&stored))
				require.Equal(t, record, stored)
			}
		})
	}
}

func TestCLMalformedRecordPartialSuccess(t *testing.T) {
	h := startReceiver(t)
	request, _ := exportRequest(t, clFixtures(t)[:1])
	scope := request.GetResourceLogs()[0].GetScopeLogs()[0]
	invalid, ok := proto.Clone(scope.GetLogRecords()[0]).(*logsv1.LogRecord)
	require.True(t, ok)

	invalid.Attributes = append(invalid.Attributes, stringAttr("eth.cl.unknown_field", "invalid"))
	scope.LogRecords = append(scope.LogRecords, invalid)
	response, err := h.exportGRPC(t, request)
	require.NoError(t, err)
	require.Equal(t, int64(1), response.GetPartialSuccess().GetRejectedLogRecords())
	require.Len(t, h.takeEvents(), 1)
}
