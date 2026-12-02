package p2p

import (
	"context"
	"testing"
	"time"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/core/forkid"
	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/eth/protocols/eth"
	"github.com/ethereum/go-ethereum/p2p"
	"github.com/ethpandaops/ethcore/pkg/execution/mimicry"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/require"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const testNetworkID = 3151908

func startStatusServer(t *testing.T) string {
	t.Helper()

	key, err := crypto.GenerateKey()
	require.NoError(t, err)

	srv := &p2p.Server{Config: p2p.Config{
		PrivateKey:  key,
		MaxPeers:    10,
		ListenAddr:  "127.0.0.1:0",
		NoDiscovery: true,
		Protocols: []p2p.Protocol{{
			Name:    "eth",
			Version: 70,
			Length:  18,
			Run: func(_ *p2p.Peer, rw p2p.MsgReadWriter) error {
				if err := p2p.Send(rw, eth.StatusMsg, &eth.StatusPacket{
					ProtocolVersion: 70,
					NetworkID:       testNetworkID,
					Genesis:         common.HexToHash("0x01"),
					ForkID:          forkid.ID{Hash: [4]byte{1, 2, 3, 4}},
				}); err != nil {
					return err
				}

				for {
					msg, err := rw.ReadMsg()
					if err != nil {
						return err
					}

					if err := msg.Discard(); err != nil {
						return err
					}
				}
			},
		}},
	}}

	require.NoError(t, srv.Start())
	t.Cleanup(srv.Stop)

	return srv.Self().URLv4()
}

func TestExecutionPeerReceivesStatusWhileMimicryHoldsSession(t *testing.T) {
	ctx := context.Background()
	log := logrus.New()
	log.SetLevel(logrus.PanicLevel)

	record := startStatusServer(t)

	mimicrySession, err := mimicry.New(ctx, log, record, "xatu-mimicry")
	require.NoError(t, err)

	mimicryStatus := make(chan struct{}, 1)

	mimicrySession.OnStatus(ctx, func(_ context.Context, _ mimicry.Status) error {
		mimicryStatus <- struct{}{}

		return nil
	})

	require.NoError(t, mimicrySession.Start(ctx))
	t.Cleanup(func() { _ = mimicrySession.Stop(ctx) })

	select {
	case <-mimicryStatus:
	case <-time.After(5 * time.Second):
		t.Fatal("mimicry session never completed its status exchange")
	}

	var got *xatu.ExecutionNodeStatus

	peer, err := NewExecutionPeer(ctx, log, record, "", func(_ context.Context, status *xatu.ExecutionNodeStatus) {
		got = status
	})
	require.NoError(t, err)
	t.Cleanup(func() { _ = peer.Stop(ctx) })

	response, err := peer.Start(ctx)
	require.NoError(t, err)

	select {
	case err := <-response:
		require.NoError(t, err)
	case <-time.After(5 * time.Second):
		t.Fatal("timed out waiting for execution status")
	}

	require.NotNil(t, got)
	require.Equal(t, uint64(testNetworkID), got.GetNetworkId())
	require.Equal(t, []byte{1, 2, 3, 4}, got.GetForkId().GetHash())
}
