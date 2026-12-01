package clmimicry

import (
	"context"
	"testing"
	"time"

	"github.com/ethpandaops/xatu/pkg/output/mock"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/timestamp"
	"github.com/libp2p/go-libp2p/core/peer"
	"github.com/stretchr/testify/require"
	"go.uber.org/mock/gomock"
)

const sourceTestPublish = "PUBLISH_MESSAGE"
const sourceTestMessageID = "MsgID"
const sourceTestTopic = "Topic"

func TestTraceSourceUnknownAndExplicitOrigin(t *testing.T) {
	raw := time.Unix(1700000000, 123456789).UTC()
	event := &TraceEvent{Type: sourceTestPublish, Timestamp: raw}
	unknown := traceSourceTime(event)
	require.Equal(t, xatu.SourceTime_EXTERNAL_UNKNOWN, unknown.GetBasis())
	require.Empty(t, unknown.GetClockId())
	require.Nil(t, unknown.GetPrecisionNs())

	event.SourceClock = &timestamp.Identity{ClockID: "remote-clock", ProcessID: "remote-process", HostID: "origin-host", Basis: xatu.SourceTime_SYSTEM_WALL, PrecisionNs: 1}
	saved := traceSourceTime(event)
	event.SourceClock.HostID = "later-config"

	require.Equal(t, "origin-host", saved.GetHostId())
	require.Equal(t, raw, saved.GetOriginalDateTime().AsTime())
}

func TestPublishPreservesExactInputAndCorrection(t *testing.T) {
	for _, delta := range []time.Duration{-1234567, 0, 1234567} {
		t.Run(delta.String(), func(t *testing.T) {
			ctrl := gomock.NewController(t)
			sink := mock.NewMockSink(ctrl)
			raw := time.Unix(1700000000, 123456789).UTC()

			sink.EXPECT().HandleNewDecoratedEvent(gomock.Any(), gomock.Any()).DoAndReturn(func(_ context.Context, e *xatu.DecoratedEvent) error {
				require.Equal(t, raw, e.GetEvent().GetSourceTime().GetOriginalDateTime().AsTime())
				require.Equal(t, raw.Add(delta), e.GetEvent().GetDateTime().AsTime())
				require.Equal(t, "origin-host", e.GetEvent().GetSourceTime().GetHostId())
				require.NotEqual(t, e.GetMeta().GetClient().GetId(), e.GetEvent().GetSourceTime().GetProcessId())

				return nil
			})
			m := createTestMimicry(t, &Config{Events: EventConfig{PublishMessageEnabled: true}}, sink)
			m.processor.clockDrift = delta
			id, err := peer.Decode(examplePeerID)
			require.NoError(t, err)

			e := &TraceEvent{Type: sourceTestPublish, PeerID: id, Timestamp: raw, SourceClock: &timestamp.Identity{ClockID: "origin-clock", ProcessID: "origin-process", HostID: "origin-host", Basis: xatu.SourceTime_SYSTEM_WALL, PrecisionNs: 1}, Payload: map[string]any{sourceTestMessageID: "message", sourceTestTopic: "/eth2/aabbccdd/beacon_block/ssz_snappy"}}
			require.NoError(t, m.processor.handleHermesLibp2pEvent(context.Background(), e, createTestClientMeta(), createTestTraceMeta()))
		})
	}
}
