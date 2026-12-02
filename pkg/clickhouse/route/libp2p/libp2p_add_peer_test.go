package libp2p

import (
	"testing"

	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route/testfixture"
	libp2ppb "github.com/ethpandaops/xatu/pkg/proto/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func TestSnapshot_libp2p_add_peer(t *testing.T) {
	const (
		testPeerID  = "16Uiu2HAmPeer1"
		testNetwork = "mainnet"
	)

	expectedPeerIDKey := route.SeaHashInt64(testPeerID + testNetwork)

	testfixture.AssertSnapshot(t, newlibp2pAddPeerBatch(), &xatu.DecoratedEvent{
		Event: &xatu.Event{
			Name:     xatu.Event_LIBP2P_TRACE_ADD_PEER,
			DateTime: testfixture.TS(),
			Id:       "addp-1",
		},
		Meta: testfixture.BaseMeta(),
		Data: &xatu.DecoratedEvent_Libp2PTraceAddPeer{
			Libp2PTraceAddPeer: &libp2ppb.AddPeer{
				PeerId: wrapperspb.String(testPeerID),
			},
		},
	}, 1, map[string]any{
		"peer_id_unique_key": expectedPeerIDKey,
	})
}

func TestSnapshot_libp2p_add_peer_clock_drift(t *testing.T) {
	const colClockDrift = "meta_client_clock_drift"

	tests := []struct {
		name  string
		drift *wrapperspb.Int64Value
		want  any
	}{
		{name: "unset is NULL", drift: nil, want: nil},
		{name: "negative offset keeps its sign", drift: wrapperspb.Int64(-37), want: int64(-37)},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			meta := testfixture.BaseMeta()
			meta.Client.ClockDrift = 37
			meta.Client.ClockDriftMs = tt.drift

			testfixture.AssertSnapshot(t, newlibp2pAddPeerBatch(), &xatu.DecoratedEvent{
				Event: &xatu.Event{
					Name:     xatu.Event_LIBP2P_TRACE_ADD_PEER,
					DateTime: testfixture.TS(),
					Id:       "addp-2",
				},
				Meta: meta,
				Data: &xatu.DecoratedEvent_Libp2PTraceAddPeer{
					Libp2PTraceAddPeer: &libp2ppb.AddPeer{
						PeerId: wrapperspb.String("16Uiu2HAmPeer1"),
					},
				},
			}, 1, map[string]any{
				colClockDrift: tt.want,
			})
		})
	}
}
