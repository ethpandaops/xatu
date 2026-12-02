package otel

import (
	"fmt"
	"math"
	"sort"
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/metrics"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func validateMetric(event *xatu.DecoratedEvent, m *metrics.Metric) error {
	switch {
	case event.GetEvent().GetDateTime() == nil:
		return fmt.Errorf("event without date_time: %w", route.ErrInvalidEvent)
	case m.GetProcessId() == "" || m.GetTimeUnixNs() == nil:
		return fmt.Errorf("%s without its process_id or time: %w", event.GetEvent().GetName(), route.ErrInvalidEvent)
	case m.GetTimeUnixNs().GetValue() > math.MaxInt64 || m.GetStartTimeUnixNs().GetValue() > math.MaxInt64:
		return fmt.Errorf("%s time is beyond the DateTime64(9) range: %w", event.GetEvent().GetName(), route.ErrInvalidEvent)
	}

	return nil
}

func appendMetric(m *metrics.Metric, updated *chproto.ColDateTime, end, start *chproto.ColDateTime64, node, service, process, scope, name, unit *chproto.ColStr, attributes *chproto.ColMap[string, string]) {
	updated.Append(time.Now())
	end.Append(route.TelemetryTime(m.GetTimeUnixNs()))
	start.Append(route.TelemetryTime(m.GetStartTimeUnixNs()))
	node.Append(m.GetNodeId())
	service.Append(m.GetServiceName())
	process.Append(m.GetProcessId())
	scope.Append(m.GetScopeName())
	name.Append(m.GetName())
	unit.Append(m.GetUnit())

	keys := make([]string, 0, len(m.GetAttributes()))
	for k := range m.GetAttributes() {
		keys = append(keys, k)
	}

	sort.Strings(keys)

	kvs := make([]chproto.KV[string, string], len(keys))
	for i, k := range keys {
		kvs[i] = chproto.KV[string, string]{Key: k, Value: m.GetAttributes()[k]}
	}

	attributes.AppendKV(kvs)
}

func nullDouble(v *wrapperspb.DoubleValue) chproto.Nullable[float64] {
	if v == nil {
		return chproto.Nullable[float64]{}
	}

	return chproto.NewNullable(v.GetValue())
}
