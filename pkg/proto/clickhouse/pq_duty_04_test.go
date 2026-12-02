package clickhouse

import (
	"strings"
	"testing"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func TestDuty04QueryPresenceAndPrecision(t *testing.T) {
	const target int64 = 1800000000000000001

	zero := int64(0)

	cutoff := target + 1
	for _, late := range []*bool{nil, proto.Bool(false), proto.Bool(true)} {
		for _, deadline := range []*int64{nil, &zero, &cutoff} {
			row := OtelPqDutyCompletedRow{Late: late, DeadlineDateTimeUnixNano: deadline}
			original := row.ToProto()
			wire, err := proto.Marshal(original)
			require.NoError(t, err)

			decoded := new(OtelPqDutyCompleted)
			require.NoError(t, proto.Unmarshal(wire, decoded))
			jsonBytes, err := protojson.Marshal(decoded)
			require.NoError(t, err)

			jsonDecoded := new(OtelPqDutyCompleted)
			require.NoError(t, protojson.Unmarshal(jsonBytes, jsonDecoded))
			require.True(t, proto.Equal(original, jsonDecoded))
			require.Equal(t, late == nil, decoded.GetLate() == nil)

			if late != nil {
				require.Equal(t, *late, decoded.GetLate().GetValue())
			}

			require.Equal(t, deadline == nil, decoded.GetDeadlineDateTimeUnixNano() == nil)

			if deadline != nil {
				require.Equal(t, *deadline, decoded.GetDeadlineDateTimeUnixNano().GetValue())
			}
		}
	}

	scheduled := (&OtelPqDutyScheduledRow{ScheduledPublishDateTimeUnixNano: proto.Int64(target)}).ToProto()
	require.Equal(t, target, scheduled.GetScheduledPublishDateTimeUnixNano().GetValue())
	require.Nil(t, (&OtelPqDutyScheduledRow{}).ToProto().GetScheduledPublishDateTimeUnixNano())
}

func TestDuty04NanosecondFilters(t *testing.T) {
	const (
		networkName       = "pq-devnet-1"
		target      int64 = 1800000000000000001
	)

	network := &StringFilter{Filter: &StringFilter_Eq{Eq: networkName}}
	scheduled, err := BuildListOtelPqDutyScheduledQuery(&ListOtelPqDutyScheduledRequest{
		MetaNetworkName:                  network,
		ScheduledPublishDateTimeUnixNano: &NullableInt64Filter{Filter: &NullableInt64Filter_Eq{Eq: target}},
	})
	require.NoError(t, err)
	require.Contains(t, scheduled.Query, "_t.scheduled_publish_date_time = fromUnixTimestamp64Nano(toInt64(?))")
	require.Equal(t, []interface{}{networkName, target}, scheduled.Args)
	completed, err := BuildListOtelPqDutyCompletedQuery(&ListOtelPqDutyCompletedRequest{
		MetaNetworkName:          network,
		DeadlineDateTimeUnixNano: &NullableInt64Filter{Filter: &NullableInt64Filter_Between{Between: &Int64Range{Min: target, Max: wrapperspb.Int64(target + 1)}}},
	})
	require.NoError(t, err)
	require.True(t, strings.Contains(completed.Query, "_t.deadline_date_time BETWEEN fromUnixTimestamp64Nano(toInt64(?)) AND fromUnixTimestamp64Nano(toInt64(?))"))
	require.Equal(t, []interface{}{networkName, target, target + 1}, completed.Args)
}
