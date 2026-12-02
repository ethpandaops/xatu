package otel

import (
	"math"
	"testing"
	"time"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	pb "github.com/ethpandaops/xatu/pkg/proto/telemetry/infra"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const infraTestSchemaVersion = "eth.telemetry/0.3"

const infraTestProcessID = "11111111-1111-4111-8111-111111111111"

func TestInfraTypedNullsAndNanoseconds(t *testing.T) {
	ns := int64(1800000000000000123)
	p := &pb.NetworkSamples{Envelope: &telemetry.Envelope{NodeId: "infra/test", ServiceName: "brakebear-observer", ProcessId: infraTestProcessID, ContextId: "context", SchemaVersion: infraTestSchemaVersion, Mode: "production", EventSeq: wrapperspb.UInt64(0)}, AnchorUnixNs: uint64(ns), ObservationsValues: []uint64{0, math.MaxUint64, 0}, ObservationsValuesMissing: []string{"", "", "not_observed"}}
	e := &xatu.DecoratedEvent{Event: &xatu.Event{Name: xatu.Event_OTEL_INFRA_NETWORK_SAMPLES, DateTime: timestamppb.New(time.Unix(0, ns))}, Data: &xatu.DecoratedEvent_OtelInfraNetworkSamples{OtelInfraNetworkSamples: p}}
	b := newotelInfraNetworkSamplesBatch()
	require.NoError(t, b.FlattenTo(e))
	require.Equal(t, ns, b.EventDateTime.Row(0).UnixNano())
	require.Equal(t, uint64(ns), b.AnchorUnixNs.Row(0))
	values := b.ObservationsValues.Row(0)
	require.Len(t, values, 3)
	require.True(t, values[0].Set)
	require.Equal(t, uint64(0), values[0].Value)
	require.Equal(t, uint64(math.MaxUint64), values[1].Value)
	require.False(t, values[2].Set)
	require.Equal(t, "not_observed", b.ObservationsValuesMissing.Row(0)[2])
}

func TestInfraMalformedPresenceDoesNotMutateBatch(t *testing.T) {
	for _, p := range []*pb.NetworkSamples{
		{ObservationsValues: []uint64{0}},
		{ObservationsValues: []uint64{1}, ObservationsValuesMissing: []string{"not_observed"}},
	} {
		p.Envelope = &telemetry.Envelope{NodeId: "infra/test", ServiceName: "brakebear-observer", ProcessId: infraTestProcessID, ContextId: "ctx", SchemaVersion: infraTestSchemaVersion, Mode: "production", EventSeq: wrapperspb.UInt64(1)}
		event := &xatu.DecoratedEvent{Event: &xatu.Event{Name: xatu.Event_OTEL_INFRA_NETWORK_SAMPLES, DateTime: timestamppb.Now()}, Data: &xatu.DecoratedEvent_OtelInfraNetworkSamples{OtelInfraNetworkSamples: p}}
		batch := newotelInfraNetworkSamplesBatch()
		require.Error(t, batch.FlattenTo(event))
		require.Zero(t, batch.Rows())
	}
}
