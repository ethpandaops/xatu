package clickhouse

import (
	"math"
	"testing"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func TestCLQueryFidelity(t *testing.T) {
	const ns int64 = 1796083200123456789

	builder := uint64(math.MaxUint64)
	zero := uint64(0)
	wall := ns
	micro := ns / 1000
	row := OtelClObjectProcessedRow{EventDateTime: micro, EventDateTimeUnixNano: ns, BuilderIndex: &builder, AdmittedDateTime: &micro, AdmittedDateTimeUnixNano: &wall, AdmittedMonoNs: &zero, PayloadAvailableMissing: "not_exposed"}
	message := row.ToProto()
	wire, err := proto.Marshal(message)
	require.NoError(t, err)

	var decoded OtelClObjectProcessed
	require.NoError(t, proto.Unmarshal(wire, &decoded))
	raw, err := protojson.Marshal(&decoded)
	require.NoError(t, err)

	var back OtelClObjectProcessed
	require.NoError(t, protojson.Unmarshal(raw, &back))
	require.True(t, proto.Equal(message, &back))
	require.Equal(t, uint64(math.MaxUint64), back.GetBuilderIndex().GetValue())
	require.Equal(t, ns, back.GetAdmittedDateTimeUnixNano().GetValue())
	require.NotNil(t, back.GetAdmittedMonoNs())
	require.Zero(t, back.GetAdmittedMonoNs().GetValue())
	require.Nil(t, back.GetPayloadAvailableDateTimeUnixNano())

	request := &ListOtelClObjectProcessedRequest{MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: "test"}}, AdmittedDateTimeUnixNano: &NullableInt64Filter{Filter: &NullableInt64Filter_Between{Between: &Int64Range{Min: ns, Max: wrapperspb.Int64(ns + 1)}}}}
	query, err := BuildListOtelClObjectProcessedQuery(request)
	require.NoError(t, err)
	require.Contains(t, query.Query, "fromUnixTimestamp64Nano(toInt64(?))")
	require.Contains(t, query.Query, "admitted_date_time_unix_nano")
	require.Equal(t, []any{"test", ns, ns + 1}, query.Args)

	request.AdmittedDateTime = &NullableInt64Filter{Filter: &NullableInt64Filter_Eq{Eq: micro}}
	_, err = BuildListOtelClObjectProcessedQuery(request)
	require.Error(t, err)
}
