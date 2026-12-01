package libp2p

import (
	"math"
	"testing"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route/testfixture"
	chpb "github.com/ethpandaops/xatu/pkg/proto/clickhouse"
	ethv1 "github.com/ethpandaops/xatu/pkg/proto/eth/v1"
	libp2ppb "github.com/ethpandaops/xatu/pkg/proto/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func TestSnapshot_libp2p_gossipsub_aggregate_and_proof(t *testing.T) {
	const (
		testPeerID  = "16Uiu2HAmPeer1"
		testNetwork = "mainnet"
	)

	expectedPeerIDKey := route.SeaHashInt64(testPeerID + testNetwork)

	testfixture.AssertSnapshot(t, newlibp2pGossipsubAggregateAndProofBatch(), &xatu.DecoratedEvent{
		Event: &xatu.Event{
			Name:     xatu.Event_LIBP2P_TRACE_GOSSIPSUB_AGGREGATE_AND_PROOF,
			DateTime: testfixture.TS(),
			Id:       "gs-aggproof-1",
		},
		Meta: testfixture.MetaWithAdditional(&xatu.ClientMeta{
			AdditionalData: &xatu.ClientMeta_Libp2PTraceGossipsubAggregateAndProof{
				Libp2PTraceGossipsubAggregateAndProof: &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubAggregateAndProofData{
					Slot:           testfixture.SlotEpochAdditional(),
					Epoch:          testfixture.EpochAdditional(),
					WallclockSlot:  testfixture.WallclockSlotAdditional(),
					WallclockEpoch: testfixture.WallclockEpochAdditional(),
					Propagation:    testfixture.PropagationAdditional(),
					Metadata: &libp2ppb.TraceEventMetadata{
						PeerId: wrapperspb.String(testPeerID),
					},
				},
			},
		}),
		Data: &xatu.DecoratedEvent_Libp2PTraceGossipsubAggregateAndProof{
			Libp2PTraceGossipsubAggregateAndProof: &ethv1.SignedAggregateAttestationAndProofV2{},
		},
	}, 1, map[string]any{
		"peer_id_unique_key": expectedPeerIDKey,
	})
}

func TestReadModel_libp2p_gossipsub_aggregate_and_proof_attestation_data_index(t *testing.T) {
	for _, value := range []*uint64{nil, new(uint64(0)), new(uint64(1)), new(uint64(math.MaxUint64))} {
		row := &chpb.Libp2PGossipsubAggregateAndProofRow{AttestationDataIndex: value}
		converted := row.ToProto().GetAttestationDataIndex()

		if value == nil {
			require.Nil(t, converted)

			continue
		}

		require.NotNil(t, converted)
		require.Equal(t, *value, converted.GetValue())
	}

	query, err := chpb.BuildListLibp2PGossipsubAggregateAndProofQuery(&chpb.ListLibp2PGossipsubAggregateAndProofRequest{
		MetaNetworkName:      &chpb.StringFilter{Filter: &chpb.StringFilter_Eq{Eq: "pq-devnet-1"}},
		AttestationDataIndex: &chpb.NullableUInt64Filter{Filter: &chpb.NullableUInt64Filter_Eq{Eq: 0}},
	})
	require.NoError(t, err)
	require.Contains(t, query.Query, "attestation_data_index")
	require.Contains(t, query.Args, uint64(0))
}
