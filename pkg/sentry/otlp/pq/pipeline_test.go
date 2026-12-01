package pq_test

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/prometheus/client_golang/prometheus"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
	collectorlogs "go.opentelemetry.io/proto/otlp/collector/logs/v1"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	logsv1 "go.opentelemetry.io/proto/otlp/logs/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	tabledefs "github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/pq"
)

type harness struct {
	grpcAddr string
	httpURL  string
	registry *prometheus.Registry
	metrics  *otlp.Metrics

	mu     sync.Mutex
	ready  bool
	events []*xatu.DecoratedEvent
}

func freeAddr(t *testing.T) string {
	t.Helper()

	lis, err := net.Listen("tcp", "127.0.0.1:0")
	require.NoError(t, err)

	addr := lis.Addr().String()
	require.NoError(t, lis.Close())

	return addr
}

func clientMeta() *xatu.ClientMeta {
	return &xatu.ClientMeta{
		Name:           "test-sentry",
		Version:        "test",
		Implementation: "Xatu",
		ModuleName:     xatu.ModuleName_SENTRY,
		Ethereum: &xatu.ClientMeta_Ethereum{
			Network:   &xatu.ClientMeta_Ethereum_Network{Name: "example-devnet", Id: 12345678},
			Consensus: &xatu.ClientMeta_Ethereum_Consensus{Implementation: "lighthouse", Version: "Lighthouse/v8.0.0"},
		},
	}
}

func startReceiver(t *testing.T) *harness {
	t.Helper()

	return startReceiverWithAdmission(t, nil)
}

func startReceiverWithAdmission(t *testing.T, admit otlp.EmitFunc) *harness {
	t.Helper()

	h := &harness{grpcAddr: freeAddr(t), registry: prometheus.NewRegistry(), ready: true}
	httpAddr := freeAddr(t)
	h.httpURL = "http://" + httpAddr + otlp.LogsPath

	metrics, err := otlp.NewMetrics("xatu_sentry", h.registry)
	require.NoError(t, err)

	h.metrics = metrics

	meta := func(context.Context) (*xatu.ClientMeta, error) {
		h.mu.Lock()
		defer h.mu.Unlock()

		if !h.ready {
			return nil, errors.New("genesis is not available")
		}

		return clientMeta(), nil
	}

	emit := func(ctx context.Context, event *xatu.DecoratedEvent) otlp.Admission {
		if admit != nil {
			return admit(ctx, event)
		}

		h.mu.Lock()
		defer h.mu.Unlock()

		h.events = append(h.events, event)

		return otlp.AdmissionAdmitted
	}

	log := logrus.New()
	receiver, err := otlp.NewReceiver(log, &otlp.Config{Enabled: true, GRPCAddr: h.grpcAddr, HTTPAddr: httpAddr}, meta, emit, metrics, append(pq.Converters(), cl.Converters()...)...)
	require.NoError(t, err)
	require.NoError(t, receiver.Start(context.Background()))

	t.Cleanup(func() {
		ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()

		require.NoError(t, receiver.Stop(ctx))
	})

	return h
}

func (h *harness) setReady(ready bool) {
	h.mu.Lock()
	defer h.mu.Unlock()

	h.ready = ready
}

func (h *harness) takeEvents() []*xatu.DecoratedEvent {
	h.mu.Lock()
	defer h.mu.Unlock()

	events := h.events
	h.events = nil

	return events
}

func (h *harness) exportGRPC(t *testing.T, req *collectorlogs.ExportLogsServiceRequest) (*collectorlogs.ExportLogsServiceResponse, error) {
	t.Helper()

	conn, err := grpc.NewClient(h.grpcAddr, grpc.WithTransportCredentials(insecure.NewCredentials()))
	require.NoError(t, err)

	defer conn.Close()

	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()

	return collectorlogs.NewLogsServiceClient(conn).Export(ctx, req)
}

func (h *harness) exportHTTP(t *testing.T, req *collectorlogs.ExportLogsServiceRequest) (int, *collectorlogs.ExportLogsServiceResponse) {
	t.Helper()

	body, err := proto.Marshal(req)
	require.NoError(t, err)

	resp, err := http.Post(h.httpURL, "application/x-protobuf", bytes.NewReader(body)) //nolint:noctx // test request
	require.NoError(t, err)

	defer resp.Body.Close()

	out, err := io.ReadAll(resp.Body)
	require.NoError(t, err)

	exportResp := &collectorlogs.ExportLogsServiceResponse{}
	if resp.StatusCode == http.StatusOK {
		require.NoError(t, proto.Unmarshal(out, exportResp))
	}

	return resp.StatusCode, exportResp
}

func (h *harness) records(eventName, result string) float64 {
	families, err := h.registry.Gather()
	if err != nil {
		return -1
	}

	for _, family := range families {
		for _, m := range family.GetMetric() {
			labels := map[string]string{}
			for _, l := range m.GetLabel() {
				labels[l.GetName()] = l.GetValue()
			}

			if labels["event_name"] == eventName && labels["result"] == result {
				return m.GetCounter().GetValue()
			}
		}
	}

	return 0
}

func routeFor(t *testing.T, name xatu.Event_Name) route.Route {
	t.Helper()

	routes, err := tabledefs.All()
	require.NoError(t, err)

	for _, r := range routes {
		for _, n := range r.EventNames() {
			if n == name {
				return r
			}
		}
	}

	t.Fatalf("no route for %s", name)

	return nil
}

func flatten(t *testing.T, event *xatu.DecoratedEvent) (route.Route, route.ColumnarBatch) {
	t.Helper()

	r := routeFor(t, event.GetEvent().GetName())
	batch := r.NewBatch()
	require.NoError(t, batch.FlattenTo(event))
	require.Equal(t, 1, batch.Rows())

	for _, col := range batch.Input() {
		require.Equal(t, 1, col.Data.Rows(), "column %s of %s", col.Name, r.TableName())
	}

	return r, batch
}

func snapshotRow(t *testing.T, batch route.ColumnarBatch) map[string]any {
	t.Helper()

	snapshotter, ok := batch.(route.Snapshotter)
	require.True(t, ok)

	return snapshotter.Snapshot()[0]
}

func TestFixturesRoundTrip(t *testing.T) {
	fixtures := loadFixtures(t)
	require.Len(t, fixtures, 18+21+14+44)

	h := startReceiver(t)
	req, ordered := exportRequest(t, fixtures)

	transports := map[string]func() []*xatu.DecoratedEvent{
		grpcTransport: func() []*xatu.DecoratedEvent {
			resp, err := h.exportGRPC(t, req)
			require.NoError(t, err)
			require.Nil(t, resp.GetPartialSuccess(), "every fixture converts")

			return h.takeEvents()
		},
		httpTransport: func() []*xatu.DecoratedEvent {
			code, resp := h.exportHTTP(t, req)
			require.Equal(t, http.StatusOK, code)
			require.Nil(t, resp.GetPartialSuccess(), "every fixture converts")

			return h.takeEvents()
		},
	}

	for transport, export := range transports {
		t.Run(transport, func(t *testing.T) {
			events := export()
			require.Len(t, events, len(ordered))

			for i, f := range ordered {
				t.Run(f.name, func(t *testing.T) {
					event := events[i]
					assert.Equal(t, f.record["timestamp_unix_ns"], strconv.FormatInt(event.GetEvent().GetDateTime().AsTime().UnixNano(), 10))

					r, batch := flatten(t, event)
					snapshot := snapshotRow(t, batch)
					got := rowToRecord(t, eventNameOf(r), normalizeSnapshot(t, snapshot))
					assert.Equal(t, canonicalJSON(t, f.record), canonicalJSON(t, got))

					assert.Equal(t, "test-sentry", snapshot["meta_client_name"])
					assert.Equal(t, "example-devnet", snapshot["meta_network_name"])
					assert.Equal(t, "lighthouse", snapshot["meta_consensus_implementation"])
				})
			}
		})
	}

	contexts := 0

	for _, f := range fixtures {
		if f.record["event_name"] == "pq.context" {
			contexts++
		}
	}

	assert.InDelta(t, 2*contexts, h.records("pq.context", "admitted"), 0)
}

func eventNameOf(r route.Route) string {
	family, name, _ := strings.Cut(strings.TrimPrefix(r.TableName(), "otel_"), "_")

	return family + "." + name
}

func TestUnsupportedEventsAreAcceptedAndCounted(t *testing.T) {
	h := startReceiver(t)
	h.setReady(false)

	fixtures := loadFixtures(t)
	unknownName := logRecord(t, fixtures[0])
	unknownName.EventName = unknownCLTestEvent

	unknownVersion := logRecord(t, fixtures[0])
	for _, kv := range unknownVersion.GetAttributes() {
		if kv.GetKey() == "eth.telemetry.schema_version" {
			kv.Value = &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: "eth.telemetry/0.2"}}
		}
	}

	req := &collectorlogs.ExportLogsServiceRequest{ResourceLogs: []*logsv1.ResourceLogs{{
		Resource:  resource("node-a", "lighthouse-bn", "11111111-1111-4111-8111-111111111111"),
		ScopeLogs: []*logsv1.ScopeLogs{{LogRecords: []*logsv1.LogRecord{unknownName, unknownVersion}}},
	}}}

	resp, err := h.exportGRPC(t, req)
	require.NoError(t, err, "unsupported records never fail an export, even before client metadata is ready")
	assert.Nil(t, resp.GetPartialSuccess())

	code, httpResp := h.exportHTTP(t, req)
	assert.Equal(t, http.StatusOK, code)
	assert.Nil(t, httpResp.GetPartialSuccess())

	assert.Empty(t, h.takeEvents())
	assert.InDelta(t, 4, h.records("unsupported", "unsupported"), 0, "client-supplied names never become label values")
	assert.InDelta(t, 0, h.records(unknownCLTestEvent, "unsupported"), 0)
}

func TestNotReadyFailsAsUnavailable(t *testing.T) {
	h := startReceiver(t)
	h.setReady(false)

	req, _ := exportRequest(t, loadFixtures(t)[:2])
	scope := req.GetResourceLogs()[0].GetScopeLogs()[0]
	unsupported := proto.CloneOf(scope.GetLogRecords()[0])
	unsupported.EventName = unknownCLTestEvent
	scope.LogRecords = append(scope.GetLogRecords(), unsupported)

	_, err := h.exportGRPC(t, req)
	assert.Equal(t, codes.Unavailable, status.Code(err))

	code, _ := h.exportHTTP(t, req)
	assert.Equal(t, http.StatusServiceUnavailable, code)

	assert.Empty(t, h.takeEvents())
	assert.InDelta(t, 4, h.records("pq.context", "unavailable"), 0)
	assert.InDelta(t, 2, h.records("unsupported", "unsupported"), 0)

	h.setReady(true)

	_, err = h.exportGRPC(t, req)
	require.NoError(t, err)
	assert.Len(t, h.takeEvents(), 2, "the retried export is accepted once metadata is ready")
}

func TestOutputAdmissionResponses(t *testing.T) {
	const (
		admitted   = "admitted"
		filtered   = "filtered"
		rejected   = "admission_rejected"
		incomplete = "admission_incomplete"
		unknown    = "admission_unknown"
	)

	cases := []struct {
		name          string
		outcomes      []otlp.Admission
		counts        map[string]float64
		rejectedCount int64
		retryable     bool
		malformed     bool
	}{
		{name: "empty"},
		{name: "admitted", outcomes: []otlp.Admission{otlp.AdmissionAdmitted}, counts: map[string]float64{admitted: 1}},
		{name: "filtered", outcomes: []otlp.Admission{otlp.AdmissionFiltered}, counts: map[string]float64{filtered: 1}},
		{name: "unknown", outcomes: []otlp.Admission{otlp.AdmissionUnknown}, counts: map[string]float64{unknown: 1}},
		{
			name: "zero_admission", outcomes: []otlp.Admission{otlp.AdmissionUnavailable, otlp.AdmissionUnavailable},
			counts: map[string]float64{rejected: 2}, retryable: true,
		},
		{
			name: "queue_recovers_mid_request", outcomes: []otlp.Admission{otlp.AdmissionUnavailable, otlp.AdmissionAdmitted, otlp.AdmissionUnavailable},
			counts: map[string]float64{admitted: 1, rejected: 2, "rejected": 1}, rejectedCount: 3, malformed: true,
		},
		{
			name: "permanent_refusal", outcomes: []otlp.Admission{otlp.AdmissionRejected},
			counts: map[string]float64{rejected: 1}, rejectedCount: 1,
		},
		{
			name: "incomplete_fanout", outcomes: []otlp.Admission{otlp.AdmissionIncomplete},
			counts: map[string]float64{incomplete: 1}, rejectedCount: 1,
		},
		{
			name: "opaque_side_effect", outcomes: []otlp.Admission{otlp.AdmissionUnknown, otlp.AdmissionUnavailable},
			counts: map[string]float64{unknown: 1, rejected: 1}, rejectedCount: 1,
		},
	}
	fixture := loadFixtures(t)[0]

	for _, tc := range cases {
		for _, transport := range []string{grpcTransport, httpTransport} {
			t.Run(tc.name+"/"+transport, func(t *testing.T) {
				var dispatched atomic.Int32

				h := startReceiverWithAdmission(t, func(context.Context, *xatu.DecoratedEvent) otlp.Admission {
					return tc.outcomes[dispatched.Add(1)-1]
				})

				records := make([]*logsv1.LogRecord, 0, len(tc.outcomes)+2)
				if tc.malformed {
					malformed := logRecord(t, fixture)
					malformed.TimeUnixNano = 0
					records = append(records, malformed)
				}

				for range tc.outcomes {
					records = append(records, logRecord(t, fixture))
				}

				if tc.retryable {
					unsupported := logRecord(t, fixture)
					unsupported.EventName = unknownCLTestEvent
					records = append(records, unsupported)
				}

				req := &collectorlogs.ExportLogsServiceRequest{ResourceLogs: []*logsv1.ResourceLogs{{
					Resource:  resource("node-a", "lighthouse-bn", "11111111-1111-4111-8111-111111111111"),
					ScopeLogs: []*logsv1.ScopeLogs{{LogRecords: records}},
				}}}

				var resp *collectorlogs.ExportLogsServiceResponse

				if transport == grpcTransport {
					var err error

					resp, err = h.exportGRPC(t, req)
					if tc.retryable {
						require.Equal(t, codes.Unavailable, status.Code(err))
					} else {
						require.NoError(t, err)
					}
				} else {
					var code int

					code, resp = h.exportHTTP(t, req)
					if tc.retryable {
						require.Equal(t, http.StatusServiceUnavailable, code)
					} else {
						require.Equal(t, http.StatusOK, code)
					}
				}

				if tc.rejectedCount == 0 {
					assert.Nil(t, resp.GetPartialSuccess())
				} else {
					require.NotNil(t, resp.GetPartialSuccess())
					assert.Equal(t, tc.rejectedCount, resp.GetPartialSuccess().GetRejectedLogRecords())
				}

				if tc.retryable {
					assert.InDelta(t, 1, h.records("unsupported", "unsupported"), 0)
				}

				assert.EqualValues(t, len(tc.outcomes), dispatched.Load())

				for result, count := range tc.counts {
					assert.InDelta(t, count, h.records("pq.context", result), 0, result)
				}

				assert.Zero(t, h.records("pq.context", "accepted"))
			})
		}
	}
}

func TestInvalidRecordsAreRejectedThroughPartialSuccess(t *testing.T) {
	h := startReceiver(t)
	fixtures := loadFixtures(t)

	good := logRecord(t, fixtures[0])

	unknownField := logRecord(t, fixtures[0])
	unknownField.Attributes = append(unknownField.Attributes, stringAttr("pq.not_in_schema", "x"))

	duplicateKey := logRecord(t, fixtures[0])
	duplicateKey.Attributes = append(duplicateKey.Attributes, stringAttr("pq.network", "again"))

	floatNs := logRecord(t, fixtures[0])
	setAttr(floatNs, "pq.slot_ns", &commonv1.AnyValue{Value: &commonv1.AnyValue_DoubleValue{DoubleValue: 1.2e10}})

	req := &collectorlogs.ExportLogsServiceRequest{ResourceLogs: []*logsv1.ResourceLogs{{
		Resource:  resource("node-a", "lighthouse-bn", "11111111-1111-4111-8111-111111111111"),
		ScopeLogs: []*logsv1.ScopeLogs{{LogRecords: []*logsv1.LogRecord{good, unknownField, duplicateKey, floatNs}}},
	}}}

	resp, err := h.exportGRPC(t, req)
	require.NoError(t, err)
	assert.Equal(t, int64(3), resp.GetPartialSuccess().GetRejectedLogRecords())
	assert.Contains(t, resp.GetPartialSuccess().GetErrorMessage(), "pq.not_in_schema: unknown field")
	assert.Len(t, h.takeEvents(), 1)
	assert.InDelta(t, 3, h.records("pq.context", "rejected"), 0)
}

func setAttr(record *logsv1.LogRecord, key string, value *commonv1.AnyValue) {
	for _, kv := range record.GetAttributes() {
		if kv.GetKey() == key {
			kv.Value = value
		}
	}
}

func TestRejectionReasons(t *testing.T) {
	h := startReceiver(t)
	fixture := loadFixtures(t)[0]

	cases := map[string]func(*logsv1.LogRecord){
		"attributes.eth.telemetry.mode": func(r *logsv1.LogRecord) {
			setAttr(r, "eth.telemetry.mode", &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: "staging"}})
		},
		"pq.genesis_unix_ns: 9300000000000000000 is beyond the nanosecond time range": func(r *logsv1.LogRecord) {
			setAttr(r, "pq.genesis_unix_ns", &commonv1.AnyValue{Value: &commonv1.AnyValue_StringValue{StringValue: "9300000000000000000"}})
		},
	}

	for want, mutate := range cases {
		record := logRecord(t, fixture)
		mutate(record)

		resp, err := h.exportGRPC(t, &collectorlogs.ExportLogsServiceRequest{ResourceLogs: []*logsv1.ResourceLogs{{
			Resource:  resource("node-a", "lighthouse-bn", "11111111-1111-4111-8111-111111111111"),
			ScopeLogs: []*logsv1.ScopeLogs{{LogRecords: []*logsv1.LogRecord{record}}},
		}}})
		require.NoError(t, err)
		assert.Contains(t, resp.GetPartialSuccess().GetErrorMessage(), want)
	}

	assert.Empty(t, h.takeEvents())
}

func TestDuplicateEventsPassThrough(t *testing.T) {
	h := startReceiver(t)
	req, _ := exportRequest(t, loadFixtures(t)[2:3])

	for range 2 {
		_, err := h.exportGRPC(t, req)
		require.NoError(t, err)
	}

	events := h.takeEvents()
	require.Len(t, events, 2)

	_, first := flatten(t, events[0])
	_, second := flatten(t, events[1])
	a, b := snapshotRow(t, first), snapshotRow(t, second)

	for _, col := range []string{"meta_network_name", "event_date_time", "node_id", "service_name", processIDKey, "event_seq"} {
		assert.Equal(t, a[col], b[col], col)
	}

	assert.NotEqual(t, events[0].GetEvent().GetId(), events[1].GetEvent().GetId())
}
