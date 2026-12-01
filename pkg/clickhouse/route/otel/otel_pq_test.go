package otel

import (
	"math"
	"testing"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route/testfixture"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func TestTimeBeyondDateTime64RejectsEventWithoutAppending(t *testing.T) {
	batch := newotelPqDutyScheduledBatch()

	err := batch.FlattenTo(&xatu.DecoratedEvent{
		Event: &xatu.Event{Name: xatu.Event_OTEL_PQ_DUTY_SCHEDULED, DateTime: testfixture.TS()},
		Meta:  testfixture.BaseMeta(),
		Data: &xatu.DecoratedEvent_OtelPqDutyScheduled{OtelPqDutyScheduled: &pq.DutyScheduled{
			Envelope: &telemetry.Envelope{ProcessId: "11111111-1111-4111-8111-111111111111", EventSeq: wrapperspb.UInt64(3)},
			Known: &pq.Time{
				ProcessId: "11111111-1111-4111-8111-111111111111",
				UnixNs:    wrapperspb.UInt64(1_800_000_000_000_000_000),
				MonoNs:    wrapperspb.UInt64(1),
			},
			ProposalUnixNs: wrapperspb.UInt64(math.MaxInt64 + 1),
		}},
	})

	require.ErrorIs(t, err, route.ErrInvalidEvent)
	require.ErrorContains(t, err, "proposal_unix_ns")
	require.Equal(t, 0, batch.Rows())
	require.Equal(t, 0, batch.UpdatedDateTime.Rows())
}
