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
)

func TestSourceColumnsWithAndWithoutClientMetadata(t *testing.T) {
	raw := time.Unix(1700000000, 123456789).UTC()
	batch := newlibp2pPublishMessageBatch()

	for _, meta := range []*xatu.Meta{nil, testfixture.BaseMeta()} {
		e := &xatu.DecoratedEvent{Event: &xatu.Event{Name: xatu.Event_LIBP2P_TRACE_PUBLISH_MESSAGE, DateTime: timestamppb.New(raw.Add(-1234567)), SourceTime: timestamp.Source(raw, timestamp.Identity{Basis: xatu.SourceTime_SYSTEM_WALL, ClockID: "origin", PrecisionNs: 1})}, Meta: meta, Data: &xatu.DecoratedEvent_Libp2PTracePublishMessage{Libp2PTracePublishMessage: &libp2ppb.PublishMessage{}}}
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
