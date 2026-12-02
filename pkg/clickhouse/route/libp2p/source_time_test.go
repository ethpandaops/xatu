package libp2p

import (
	"testing"
	"time"

	"github.com/ClickHouse/ch-go/proto"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route/testfixture"
	libp2ppb "github.com/ethpandaops/xatu/pkg/proto/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/timestamp"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

const sourceTimeTestClock = "origin"

func TestSourceColumnsWithAndWithoutClientMetadata(t *testing.T) {
	raw := time.Unix(1700000000, 123456789).UTC()
	batch := newlibp2pPublishMessageBatch()

	for _, meta := range []*xatu.Meta{nil, testfixture.BaseMeta()} {
		e := &xatu.DecoratedEvent{Event: &xatu.Event{Name: xatu.Event_LIBP2P_TRACE_PUBLISH_MESSAGE, DateTime: timestamppb.New(raw.Add(-1234567)), SourceTime: timestamp.Source(raw, timestamp.Identity{Basis: xatu.SourceTime_SYSTEM_WALL, ClockID: sourceTimeTestClock, PrecisionNs: 1})}, Meta: meta, Data: &xatu.DecoratedEvent_Libp2PTracePublishMessage{Libp2PTracePublishMessage: &libp2ppb.PublishMessage{}}}
		require.NoError(t, batch.FlattenTo(e))
	}

	old := &xatu.DecoratedEvent{Event: &xatu.Event{Name: xatu.Event_LIBP2P_TRACE_PUBLISH_MESSAGE, DateTime: timestamppb.New(raw)}, Data: &xatu.DecoratedEvent_Libp2PTracePublishMessage{Libp2PTracePublishMessage: &libp2ppb.PublishMessage{}}}
	require.NoError(t, batch.FlattenTo(old))

	for _, c := range batch.Input() {
		require.Equal(t, 3, c.Data.Rows(), c.Name)
	}
	// Read the actual generated columns used for native ClickHouse inserts.
	for _, col := range []*proto.ColNullable[time.Time]{batch.MetaSourceDateTime, batch.MetaSourceCorrectedDateTime} {
		require.False(t, col.Row(2).Set)
		require.True(t, col.Row(0).Set)
	}
}

// Size provenance and source time must coexist in all three overlapping routes.
//
//nolint:goconst // Literal column names make this cross-schema regression explicit.
func TestSourceTimeAndMessageSizeColumns(t *testing.T) {
	raw := time.Unix(1700000000, 123456789).UTC()
	corrected := raw.Add(-1234567)

	fields := messageSizeFields{size: wrapperspb.UInt32(0), compressed: wrapperspb.UInt32(0), uncompressed: wrapperspb.UInt32(84), source: wrapperspb.String("snappy_cache")}

	for table, tb := range messageSizeEvents(fields) {
		t.Run(table, func(t *testing.T) {
			tb.event.Event.DateTime = timestamppb.New(corrected)
			tb.event.Meta.Client.ClockDriftMs = wrapperspb.Int64(-1)
			tb.event.Event.SourceTime = timestamp.Source(raw, timestamp.Identity{Basis: xatu.SourceTime_SYSTEM_WALL, ClockID: sourceTimeTestClock, PrecisionNs: 1})
			testfixture.AssertSnapshot(t, tb.batch, tb.event, 1, map[string]any{
				colMessageSize: uint32(0), colMessageSizeCompressed: uint32(0), colMessageSizeUncompressed: uint32(84), colMessageSizeSource: "snappy_cache",
				"meta_client_clock_drift": int64(-1),
				"meta_source_date_time":   raw.UnixNano(), "meta_source_corrected_date_time": corrected.UnixNano(),
				"meta_source_time_basis": "system_wall", "meta_source_clock_id": sourceTimeTestClock, "meta_source_time_precision_ns": uint64(1),
			})
		})
	}
}
