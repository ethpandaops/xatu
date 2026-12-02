package infra

import (
	"bytes"
	"compress/gzip"
	"context"
	"io"
	"net"
	"net/http"
	"os"
	"sync"
	"testing"
	"time"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/require"
	collectorv1 "go.opentelemetry.io/proto/otlp/collector/logs/v1"
	logsv1 "go.opentelemetry.io/proto/otlp/logs/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/protobuf/proto"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

func freeAddress(t *testing.T) string {
	t.Helper()

	l, err := net.Listen("tcp", "127.0.0.1:0")
	require.NoError(t, err)

	addr := l.Addr().String()
	require.NoError(t, l.Close())

	return addr
}
func TestCapturedRequestsThroughGRPCAndHTTP(t *testing.T) {
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()

	registry := prometheus.NewRegistry()
	metrics, err := otlp.NewMetrics("infra_test", registry)
	require.NoError(t, err)

	var (
		mu     sync.Mutex
		events []*xatu.DecoratedEvent
	)

	grpcAddr, httpAddr := freeAddress(t), freeAddress(t)
	receiver, err := otlp.NewReceiver(logrus.New(), &otlp.Config{Enabled: true, GRPCAddr: grpcAddr, HTTPAddr: httpAddr}, func(context.Context) (*xatu.ClientMeta, error) { return &xatu.ClientMeta{Name: "collector"}, nil }, func(_ context.Context, e *xatu.DecoratedEvent) otlp.Admission {
		mu.Lock()
		defer mu.Unlock()

		events = append(events, e)

		return otlp.AdmissionAdmitted
	}, metrics, Converters()...)
	require.NoError(t, err)

	require.NoError(t, receiver.Start(ctx))
	defer func() { require.NoError(t, receiver.Stop(context.Background())) }()

	conn, err := grpc.NewClient(grpcAddr, grpc.WithTransportCredentials(insecure.NewCredentials()))
	require.NoError(t, err)

	defer conn.Close()

	client := collectorv1.NewLogsServiceClient(conn)
	b, err := os.ReadFile("testdata/brakebear-request-0.pb")
	require.NoError(t, err)

	var req collectorv1.ExportLogsServiceRequest
	require.NoError(t, proto.Unmarshal(b, &req))
	resp, err := client.Export(ctx, &req)
	require.NoError(t, err)
	require.Zero(t, resp.GetPartialSuccess().GetRejectedLogRecords())

	b, err = os.ReadFile("testdata/brakebear-request-1.pb")
	require.NoError(t, err)

	var compressed bytes.Buffer

	zw := gzip.NewWriter(&compressed)
	_, err = zw.Write(b)
	require.NoError(t, err)
	require.NoError(t, zw.Close())

	request, err := http.NewRequestWithContext(ctx, http.MethodPost, "http://"+httpAddr+"/v1/logs", &compressed)
	require.NoError(t, err)
	request.Header.Set("Content-Type", "application/x-protobuf")
	request.Header.Set("Content-Encoding", "gzip")
	response, err := http.DefaultClient.Do(request)
	require.NoError(t, err)

	defer response.Body.Close()

	require.Equal(t, http.StatusOK, response.StatusCode)
	body, err := io.ReadAll(response.Body)
	require.NoError(t, err)

	var responseProto collectorv1.ExportLogsServiceResponse
	require.NoError(t, proto.Unmarshal(body, &responseProto))
	require.Zero(t, responseProto.GetPartialSuccess().GetRejectedLogRecords())
	mu.Lock()
	require.Len(t, events, 2)
	require.NotNil(t, events[0].GetOtelInfraNetworkContext())
	require.NotNil(t, events[1].GetOtelInfraNetworkSamples())
	require.Equal(t, "integration-host", events[1].GetOtelInfraNetworkSamples().GetHostId())
	mu.Unlock()
	// One malformed record must not reject its valid neighbour or reach the
	// output queue. Exercise real gRPC partial-success accounting.
	mixed, ok := proto.Clone(&req).(*collectorv1.ExportLogsServiceRequest)
	require.True(t, ok)

	logs := mixed.GetResourceLogs()[0].GetScopeLogs()[0]

	bad, ok := proto.Clone(logs.GetLogRecords()[0]).(*logsv1.LogRecord)
	require.True(t, ok)

	for _, a := range bad.GetAttributes() {
		if a.GetKey() == "eth.infra.network.contract_version" {
			a.Value = av(true) // wrong type, not merely unsupported version
		}
	}

	logs.LogRecords = append(logs.LogRecords, bad)
	resp, err = client.Export(ctx, mixed)
	require.NoError(t, err)
	require.Equal(t, int64(1), resp.GetPartialSuccess().GetRejectedLogRecords())
	mu.Lock()
	require.Len(t, events, 3) // only the valid context was admitted
	mu.Unlock()
	// Unsupported contract versions have their own counter, not malformed-record
	// rejection. They must not reach the output queue.
	for _, r := range req.GetResourceLogs() {
		for _, s := range r.GetScopeLogs() {
			for _, l := range s.GetLogRecords() {
				for _, a := range l.GetAttributes() {
					if a.GetKey() == "eth.infra.network.contract_version" {
						a.Value = av("brakebear.network/99")
					}
				}
			}
		}
	}

	resp, err = client.Export(ctx, &req)
	require.NoError(t, err)
	require.Zero(t, resp.GetPartialSuccess().GetRejectedLogRecords())
	mu.Lock()
	require.Len(t, events, 3)
	mu.Unlock()

	counters, err := registry.Gather()
	require.NoError(t, err)

	unsupported := float64(0)

	for _, f := range counters {
		if f.GetName() == "infra_test_otlp_log_records_total" {
			for _, m := range f.GetMetric() {
				for _, l := range m.GetLabel() {
					if l.GetName() == "result" && l.GetValue() == "unsupported" {
						unsupported += m.GetCounter().GetValue()
					}
				}
			}
		}
	}

	require.Equal(t, float64(1), unsupported)
}
