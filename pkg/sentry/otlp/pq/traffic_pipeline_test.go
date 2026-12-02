package pq_test

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"testing"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"

	collectorlogs "go.opentelemetry.io/proto/otlp/collector/logs/v1"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/traffic"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/proto"
)

const (
	trafficGRPC = "grpc"
	trafficHTTP = "http"
)

func trafficFixtures(t *testing.T) []fixture {
	t.Helper()

	out := []fixture{}

	for _, file := range []string{"bandwidth.examples.json", "infra.examples.json", "infra.queue.examples.json", "lighthouse-bandwidth.json", "lighthouse-mirror.json", "lighthouse-partial.json", "brakebear-capture.json"} {
		path := "../traffic/testdata/" + file

		b, err := os.ReadFile(path)
		if os.IsNotExist(err) {
			continue
		}

		require.NoError(t, err)

		var records []json.RawMessage
		require.NoError(t, json.Unmarshal(b, &records))

		for i, raw := range records {
			r, err := traffic.DecodeJSON(raw)
			require.NoError(t, err)

			var d struct{ Data json.RawMessage }
			require.NoError(t, json.Unmarshal(raw, &d))
			members, ok := orderedJSON(t, d.Data).([]member)
			require.True(t, ok)

			out = append(out, fixture{name: fmt.Sprintf("%s/%d", file, i), raw: raw, record: r, data: members})
		}
	}

	var cases struct {
		Valid []struct {
			Name   string
			Record json.RawMessage
		}
	}
	readJSON(t, "../traffic/testdata/bandwidth.conformance.json", &cases)

	for _, c := range cases.Valid {
		r, err := traffic.DecodeJSON(c.Record)
		require.NoError(t, err)

		var d struct{ Data json.RawMessage }
		require.NoError(t, json.Unmarshal(c.Record, &d))
		members, ok := orderedJSON(t, d.Data).([]member)
		require.True(t, ok)

		out = append(out, fixture{name: c.Name, raw: c.Record, record: r, data: members})
	}

	return out
}
func TestTrafficHTTPGRPCStorageShape(t *testing.T) {
	for _, transport := range []string{trafficHTTP, trafficGRPC} {
		t.Run(transport, func(t *testing.T) {
			h := startReceiver(t)
			req, fixtures := exportRequest(t, trafficFixtures(t))

			var err error

			if transport == trafficHTTP {
				code, resp := h.exportHTTP(t, req)
				require.Equal(t, 200, code)
				require.Zero(t, resp.GetPartialSuccess().GetRejectedLogRecords())
			} else {
				resp, e := h.exportGRPC(t, req)
				err = e

				require.Zero(t, resp.GetPartialSuccess().GetRejectedLogRecords())
			}

			require.NoError(t, err)

			events := h.takeEvents()
			require.Len(t, events, len(fixtures))

			for i, e := range events {
				if _, name := traffic.Payload(e); name == "" {
					continue
				}

				r, err := traffic.DecodeEvent(e)
				require.NoError(t, err, fixtures[i].name)
				require.Equal(t, fixtures[i].record, r)

				wire, err := proto.Marshal(e)
				require.NoError(t, err)

				clone := e.ProtoReflect().New().Interface()
				require.NoError(t, proto.Unmarshal(wire, clone))
				require.True(t, proto.Equal(e, clone))
				_, b := flatten(t, e)
				require.Equal(t, 1, b.Rows())
			}
		})
	}
}
func TestBrakebearActualProtobufHTTPGRPC(t *testing.T) {
	for _, transport := range []string{trafficHTTP, trafficGRPC} {
		t.Run(transport, func(t *testing.T) {
			h := startReceiver(t)

			for i := 0; i < 2; i++ {
				raw, err := os.ReadFile(fmt.Sprintf("../traffic/testdata/brakebear-request-%d.pb", i))
				require.NoError(t, err)

				req := new(collectorlogs.ExportLogsServiceRequest)
				require.NoError(t, proto.Unmarshal(raw, req))

				if transport == trafficHTTP {
					status, response := h.exportHTTP(t, req)
					require.Equal(t, 200, status)
					require.Zero(t, response.GetPartialSuccess().GetRejectedLogRecords())
				} else {
					response, err := h.exportGRPC(t, req)
					require.NoError(t, err)
					require.Zero(t, response.GetPartialSuccess().GetRejectedLogRecords())
				}
			}

			events := h.takeEvents()

			records := make([]map[string]any, 0, len(events))
			for _, e := range events {
				r, err := traffic.DecodeEvent(e)
				require.NoError(t, err)

				records = append(records, r)
			}

			require.Len(t, records, 2)
			_, err := traffic.Reconcile(records)
			require.NoError(t, err)
		})
	}
}

func TestTrafficPartialSuccess(t *testing.T) {
	for _, transport := range []string{trafficHTTP, trafficGRPC} {
		t.Run(transport, func(t *testing.T) {
			fixtures := trafficFixtures(t)

			var selected []fixture

			for _, f := range fixtures {
				if traffic.Text(f.record, "event_name") == traffic.InfraContext {
					selected = append(selected, f)

					break
				}
			}

			require.Len(t, selected, 1)
			req, _ := exportRequest(t, selected)
			scope := req.GetResourceLogs()[0].GetScopeLogs()[0]
			good := scope.GetLogRecords()[0]
			malformed := proto.CloneOf(good)
			malformed.Attributes = append(malformed.Attributes, &commonv1.KeyValue{Key: "pq.foreign", Value: &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: "invalid"}}})

			unsupported := proto.CloneOf(good)
			for _, kv := range unsupported.GetAttributes() {
				if kv.GetKey() == "eth.infra.network.contract_version" {
					kv.Value = &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: "brakebear.network/99"}}
				}
			}

			scope.LogRecords = append(scope.LogRecords, malformed, unsupported, proto.CloneOf(good))
			admitted := 0

			h := startReceiverWithAdmission(t, func(context.Context, *xatu.DecoratedEvent) otlp.Admission {
				admitted++
				if admitted == 1 {
					return otlp.AdmissionAdmitted
				}

				return otlp.AdmissionUnavailable
			})
			if transport == trafficHTTP {
				status, response := h.exportHTTP(t, req)
				require.Equal(t, 200, status)
				require.EqualValues(t, 2, response.GetPartialSuccess().GetRejectedLogRecords())
			} else {
				response, err := h.exportGRPC(t, req)
				require.NoError(t, err)
				require.EqualValues(t, 2, response.GetPartialSuccess().GetRejectedLogRecords())
			}

			require.Equal(t, 2, admitted)
			require.Equal(t, 1.0, h.records("unsupported", "unsupported"))
			require.Equal(t, 1.0, h.records(traffic.InfraContext, "rejected"))
		})
	}
}
