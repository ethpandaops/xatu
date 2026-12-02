package clickhouse

import (
	"math"
	"testing"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/encoding/protojson"
)

func TestTrafficQueryFidelity(t *testing.T) {
	row := &OtelClTrafficRow{EventDateTimeUnixNano: 1234567890123456789, PayloadBytes: []uint64{0, 0, math.MaxUint64}, PayloadBytesNulls: []uint8{1, 0, 0}, Units: []uint64{0, 0, 1}, UnitsNulls: []uint8{1, 0, 0}}
	p := row.ToProto()
	require.True(t, p.GetPayloadBytesNulls()[0])
	require.False(t, p.GetPayloadBytesNulls()[1])
	require.Equal(t, uint64(0), p.GetPayloadBytes()[1])
	require.Equal(t, uint64(math.MaxUint64), p.GetPayloadBytes()[2])
	require.Equal(t, int64(1234567890123456789), p.GetEventDateTimeUnixNano())

	row.EventDateTimeUnixNano++
	require.Equal(t, p.GetEventDateTimeUnixNano()+1, row.ToProto().GetEventDateTimeUnixNano())

	b, err := protojson.Marshal(p)
	require.NoError(t, err)

	var restored OtelClTraffic
	require.NoError(t, protojson.Unmarshal(b, &restored))
	require.True(t, restored.GetPayloadBytesNulls()[0])
	require.Equal(t, uint64(math.MaxUint64), restored.GetPayloadBytes()[2])

	req := &ListOtelClTrafficRequest{MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: "fixture"}}, EventDateTimeUnixNano: &Int64Filter{Filter: &Int64Filter_Eq{Eq: 1234567890123456789}}}
	q, err := BuildListOtelClTrafficQuery(req)
	require.NoError(t, err)
	require.Contains(t, q.Query, "toUnixTimestamp64Nano")
	require.Contains(t, q.Query, "fromUnixTimestamp64Nano")
	require.Contains(t, q.Query, "payload_bytes_nulls")

	infra := (&OtelInfraNetworkSamplesRow{MetricValues: []uint64{0, 0, math.MaxUint64}, MetricValuesNulls: []uint8{1, 0, 0}}).ToProto()
	require.True(t, infra.GetMetricValuesNulls()[0])
	require.Equal(t, uint64(0), infra.GetMetricValues()[1])
	require.Equal(t, uint64(math.MaxUint64), infra.GetMetricValues()[2])
}
