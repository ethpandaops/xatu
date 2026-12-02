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

func TestCLStageQueryFidelity(t *testing.T) {
	const ns int64 = 1796083200123456789

	builder := uint64(math.MaxUint64)
	row := OtelClObjectStageRow{EventDateTime: ns / 1000, EventDateTimeUnixNano: ns, ObservedDateTime: ns / 1000, ObservedDateTimeUnixNano: ns, ObservedMonoNs: 0, BuilderIndex: &builder, RelatedReceiptMissing: "not_exposed", StageId: "stage-1", Stage: "execution", Outcome: "syncing"}
	message := row.ToProto()
	raw, err := protojson.Marshal(message)
	require.NoError(t, err)

	var back OtelClObjectStage
	require.NoError(t, protojson.Unmarshal(raw, &back))
	require.True(t, proto.Equal(message, &back))
	require.Equal(t, ns, back.GetObservedDateTimeUnixNano())
	require.Equal(t, uint64(math.MaxUint64), back.GetBuilderIndex().GetValue())
	require.Nil(t, back.GetRelatedReceiptId())
	require.Zero(t, back.GetObservedMonoNs())
	require.Equal(t, "syncing", back.GetOutcome())

	req := &ListOtelClObjectStageRequest{MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: "stage-test"}}, ObservedDateTimeUnixNano: &Int64Filter{Filter: &Int64Filter_Between{Between: &Int64Range{Min: ns, Max: wrapperspb.Int64(ns + 1)}}}}
	q, err := BuildListOtelClObjectStageQuery(req)
	require.NoError(t, err)
	require.Contains(t, q.Query, "fromUnixTimestamp64Nano(toInt64(?))")
	require.Contains(t, q.Query, "observed_date_time_unix_nano")
	require.Equal(t, []any{"stage-test", ns, ns + 1}, q.Args)
	req.ObservedDateTime = &Int64Filter{Filter: &Int64Filter_Eq{Eq: ns / 1000}}
	_, err = BuildListOtelClObjectStageQuery(req)
	require.Error(t, err)
}
