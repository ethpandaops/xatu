package rpcbootstrap

import (
	"context"
	"encoding/json"
	"math/big"
	"net/http"
	"net/http/httptest"
	"strconv"
	"testing"

	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/core"
	"github.com/ethereum/go-ethereum/core/forkid"
	"github.com/ethereum/go-ethereum/core/types"
	eth "github.com/ethereum/go-ethereum/eth/protocols/eth"
	"github.com/ethereum/go-ethereum/params"
	"github.com/ethpandaops/ethcore/pkg/execution/mimicry"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/require"
)

func TestValidatePeerStatus(t *testing.T) {
	snapshot := snapshotForTest(t, 1, 23_000_000, 1_750_000_000)

	require.NoError(t, validatePeerStatus(nil, snapshot))

	require.NoError(t, validatePeerStatus(
		statusForTest(1, snapshot.genesis, snapshot.forkID),
		snapshot,
	))

	require.ErrorContains(t, validatePeerStatus(
		statusForTest(56, snapshot.genesis, snapshot.forkID),
		snapshot,
	), "network id")

	require.ErrorContains(t, validatePeerStatus(
		statusForTest(1, common.HexToHash("0x01"), snapshot.forkID),
		snapshot,
	), "genesis")

	require.ErrorContains(t, validatePeerStatus(
		statusForTest(1, snapshot.genesis, forkid.ID{Hash: [4]byte{0xff, 0xff, 0xff, 0xff}, Next: 0}),
		snapshot,
	), "fork id")

	invalidNext := snapshot.forkID
	invalidNext.Next = 1

	require.ErrorContains(t, validatePeerStatus(
		statusForTest(1, snapshot.genesis, invalidNext),
		snapshot,
	), "fork id")
}

func TestValidatePeerStatusAcceptsCompatibleForkID(t *testing.T) {
	snapshot := snapshotForTest(t, 1, 23_000_000, 1_750_000_000)
	chainConfig, genesis, _, err := bootstrapNetwork(1)
	require.NoError(t, err)

	syncingForkID := forkid.NewID(chainConfig, genesis, 0, genesis.Time())

	require.NoError(t, validatePeerStatus(
		statusForTest(1, snapshot.genesis, syncingForkID),
		snapshot,
	))
}

func TestBootstrapNetworkForkIDs(t *testing.T) {
	tests := []struct {
		name      string
		networkID uint64
		headTime  uint64
		want      forkid.ID
	}{
		{
			name:      "mainnet bpo2",
			networkID: 1,
			headTime:  2_000_000_000,
			want:      forkid.ID{Hash: [4]byte{0x07, 0xc9, 0x46, 0x2e}, Next: 0},
		},
		{
			name:      "sepolia before amsterdam",
			networkID: 11155111,
			headTime:  1_791_294_815,
			want:      forkid.ID{Hash: [4]byte{0x26, 0x89, 0x56, 0xb6}, Next: 1_791_294_816},
		},
		{
			name:      "sepolia amsterdam",
			networkID: 11155111,
			headTime:  1_791_294_816,
			want:      forkid.ID{Hash: [4]byte{0x6c, 0x1d, 0x94, 0x23}, Next: 0},
		},
		{
			name:      "hoodi bpo2",
			networkID: 560048,
			headTime:  1_795_000_000,
			want:      forkid.ID{Hash: [4]byte{0x23, 0xaa, 0x13, 0x51}, Next: 0},
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			snapshot := snapshotForTest(t, tt.networkID, 30_000_000, tt.headTime)

			require.Equal(t, tt.want, snapshot.forkID)
			require.NoError(t, validatePeerStatus(
				statusForTest(tt.networkID, snapshot.genesis, tt.want),
				snapshot,
			))
		})
	}
}

func snapshotForTest(t *testing.T, networkID, headNumber, headTime uint64) *statusSnapshot {
	t.Helper()

	chainConfig, genesis, terminalTotalDifficulty, err := bootstrapNetwork(networkID)
	require.NoError(t, err)

	head := &types.Header{
		Number: new(big.Int).SetUint64(headNumber),
		Time:   headTime,
	}
	forkID := forkid.NewID(chainConfig, genesis, headNumber, headTime)

	return &statusSnapshot{
		networkID:               networkID,
		genesis:                 genesis.Hash(),
		terminalTotalDifficulty: terminalTotalDifficulty,
		headNumber:              headNumber,
		forkID:                  forkID,
		forkFilter: forkid.NewFilter(&bootstrapChain{
			config:  chainConfig,
			genesis: genesis,
			head:    head,
		}),
	}
}

func statusForTest(networkID uint64, genesis common.Hash, forkID forkid.ID) mimicry.Status {
	return &mimicry.Status69{
		StatusPacket: eth.StatusPacket{
			NetworkID: networkID,
			Genesis:   genesis,
			ForkID:    forkID,
		},
	}
}

const (
	hoodiBPO1      uint64 = 1_762_365_720
	hoodiBPO2      uint64 = 1_762_955_544
	hoodiAmsterdam uint64 = 1_797_361_944
)

var (
	hoodiBPO2Hash      = [4]byte{0x23, 0xaa, 0x13, 0x51}
	hoodiAmsterdamHash = [4]byte{0x3a, 0xe0, 0xb2, 0xe6}
	staleHoodiHash     = [4]byte{0x3d, 0x06, 0x8b, 0x59}
)

func TestStatusFollowsBootstrapEthConfig(t *testing.T) {
	bootstrap := rpcNodeForTest(t, 560048, 2_000_000, 1_795_000_000, map[string]any{
		"current": forkConfigForTest(hoodiBPO2, "0x23aa1351"),
		"next":    forkConfigForTest(hoodiAmsterdam, "0x3ae0b2e6"),
		"last":    forkConfigForTest(hoodiAmsterdam, "0x3ae0b2e6"),
	})

	require.Equal(t, forkid.ID{Hash: hoodiBPO2Hash, Next: hoodiAmsterdam}, advertisedForkID(t, bootstrap))

	bpo1 := forkid.NewID(params.HoodiChainConfig, core.DefaultHoodiGenesisBlock().ToBlock(), 0, hoodiBPO1)
	require.Equal(t, hoodiBPO2, bpo1.Next)

	for _, compatible := range []forkid.ID{
		{Hash: hoodiBPO2Hash, Next: hoodiAmsterdam},
		{Hash: hoodiBPO2Hash, Next: 0},
		{Hash: hoodiAmsterdamHash, Next: 0},
		bpo1,
	} {
		require.NoError(t, peerError(t, bootstrap, compatible), "%x/%d", compatible.Hash, compatible.Next)
	}

	require.ErrorIs(t, peerError(t, bootstrap, forkid.ID{Hash: staleHoodiHash}), forkid.ErrLocalIncompatibleOrStale)
	require.ErrorIs(t, peerError(t, bootstrap, forkid.ID{Hash: bpo1.Hash, Next: 1_793_036_568}), forkid.ErrRemoteStale)
	require.ErrorIs(t, peerError(t, bootstrap, forkid.ID{Hash: hoodiBPO2Hash, Next: 1_794_000_000}), forkid.ErrLocalIncompatibleOrStale)
}

func TestStatusFollowsForkTheChainSpecDoesNotSchedule(t *testing.T) {
	const rescheduled uint64 = 1_799_000_000

	rescheduledHash := [4]byte{0x76, 0xda, 0x9b, 0x4e}

	bootstrap := rpcNodeForTest(t, 560048, 2_100_000, 1_799_500_000, map[string]any{
		"current": forkConfigForTest(rescheduled, "0x76da9b4e"),
		"next":    nil,
		"last":    nil,
	})

	require.Equal(t, forkid.ID{Hash: rescheduledHash}, advertisedForkID(t, bootstrap))
	require.NoError(t, peerError(t, bootstrap, forkid.ID{Hash: rescheduledHash}))
	require.NoError(t, peerError(t, bootstrap, forkid.ID{Hash: hoodiBPO2Hash, Next: rescheduled}))
	require.ErrorIs(t, peerError(t, bootstrap, forkid.ID{Hash: hoodiBPO2Hash, Next: hoodiAmsterdam}), forkid.ErrRemoteStale)
}

func TestStatusFallsBackToChainSpecWithoutEthConfig(t *testing.T) {
	bootstrap := rpcNodeForTest(t, 560048, 2_000_000, 1_795_000_000, nil)

	require.Equal(t, forkid.ID{Hash: hoodiBPO2Hash}, advertisedForkID(t, bootstrap))
	require.NoError(t, peerError(t, bootstrap, forkid.ID{Hash: hoodiBPO2Hash, Next: hoodiAmsterdam}))
	require.ErrorIs(t, peerError(t, bootstrap, forkid.ID{Hash: staleHoodiHash}), forkid.ErrLocalIncompatibleOrStale)

	mainnet := rpcNodeForTest(t, 1, 24_000_000, 1_765_000_000, nil)
	require.Equal(t, forkid.ID{Hash: [4]byte{0x51, 0x67, 0xe2, 0xa6}, Next: 1_765_290_071}, advertisedForkID(t, mainnet))
}

func rpcNodeForTest(t *testing.T, networkID, headNumber, headTime uint64, ethConfig map[string]any) *Bootstrap {
	t.Helper()

	head := &types.Header{
		Number:     new(big.Int).SetUint64(headNumber),
		Time:       headTime,
		Difficulty: new(big.Int),
	}

	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var request struct {
			ID     json.RawMessage `json:"id"`
			Method string          `json:"method"`
		}

		if err := json.NewDecoder(r.Body).Decode(&request); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		response := map[string]any{"jsonrpc": "2.0", "id": request.ID}

		switch {
		case request.Method == "net_version":
			response["result"] = strconv.FormatUint(networkID, 10)
		case request.Method == "eth_getBlockByNumber":
			response["result"] = head
		case request.Method == "eth_config" && ethConfig != nil:
			response["result"] = ethConfig
		default:
			response["error"] = map[string]any{
				"code":    -32601,
				"message": "the method " + request.Method + " does not exist/is not available",
			}
		}

		w.Header().Set("Content-Type", "application/json")
		require.NoError(t, json.NewEncoder(w).Encode(response))
	}))
	t.Cleanup(server.Close)

	bootstrap, err := New(context.Background(), logrus.New(), server.URL)
	require.NoError(t, err)

	return bootstrap
}

func forkConfigForTest(activationTime uint64, forkID string) map[string]any {
	return map[string]any{
		"activationTime": activationTime,
		"blobSchedule":   map[string]any{"baseFeeUpdateFraction": 11684671, "max": 21, "target": 14},
		"chainId":        "0x88bb0",
		"forkId":         forkID,
		"precompiles":    map[string]string{"ECREC": "0x0000000000000000000000000000000000000001"},
		"systemContracts": map[string]string{
			"BEACON_ROOTS_ADDRESS": "0x000f3df6d732807ef1319fb7b8bb8522d0beac02",
		},
	}
}

func advertisedForkID(t *testing.T, bootstrap *Bootstrap) forkid.ID {
	t.Helper()

	status, err := bootstrap.Status(context.Background(), 69, nil)
	require.NoError(t, err)

	status69, ok := status.(*mimicry.Status69)
	require.True(t, ok)

	return status69.ForkID
}

func peerError(t *testing.T, bootstrap *Bootstrap, peerForkID forkid.ID) error {
	t.Helper()

	genesis := core.DefaultHoodiGenesisBlock().ToBlock().Hash()
	_, err := bootstrap.Status(context.Background(), 69, statusForTest(560048, genesis, peerForkID))

	return err
}
