package clmimicry

import (
	"context"
	"fmt"
	"math"
	"testing"
	"time"

	"github.com/OffchainLabs/go-bitfield"
	"github.com/OffchainLabs/prysm/v7/consensus-types/primitives"
	ethtypes "github.com/OffchainLabs/prysm/v7/proto/prysm/v1alpha1"
	"github.com/libp2p/go-libp2p/core/peer"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	_ "github.com/ethpandaops/xatu/pkg/clickhouse/route/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// Exercise the actual fork dispatch, transport, and ClickHouse flattening together.
// Opposite votes must remain distinct even with the same slot and committee.
func TestAggregateOriginalDataIndex(t *testing.T) {
	const (
		forkLegacy  = "legacy"
		forkElectra = "electra"
		forkGloas   = "gloas"
		forkPQ      = "pq"
	)

	routes, err := route.All()
	require.NoError(t, err)

	var aggregateRoute route.Route

	for _, r := range routes {
		if r.TableName() == "libp2p_gossipsub_aggregate_and_proof" {
			aggregateRoute = r
		}
	}

	require.NotNil(t, aggregateRoute)

	peerID, err := peer.Decode(examplePeerID)
	require.NoError(t, err)

	for _, fork := range []string{forkLegacy, forkElectra, forkGloas, forkPQ} {
		for _, vote := range []uint64{0, 1, 2, math.MaxUint64} {
			t.Run(fmt.Sprintf("%s/%d", fork, vote), func(t *testing.T) {
				mimicry, sink := newPartialTestMimicry(t, EventConfig{GossipSubAggregateAndProofEnabled: true})
				mimicry.processor.metaProvider = staticMetaProvider{}
				captured := expectSingleEvent(sink)
				data := pqTestAttestationData(301)
				data.CommitteeIndex = primitives.CommitteeIndex(vote)
				bits := bitfield.NewBitlist(2)
				bits.SetBitAt(0, true)

				committeeBits := bitfield.NewBitvector64()
				committeeBits.SetBitAt(11, true)

				topic := "/eth2/9ab4e0f1/beacon_aggregate_and_proof/ssz_snappy"
				meta := &TraceEventPayloadMetaData{PeerID: peerID.String(), Topic: topic, MsgID: "vote", MsgSize: 40000}

				var payload any

				switch fork {
				case forkLegacy:
					payload = NewSignedAggregateAttestationAndProofPayload(&ethtypes.SignedAggregateAttestationAndProof{Message: &ethtypes.AggregateAttestationAndProof{AggregatorIndex: 88, Aggregate: &ethtypes.Attestation{Data: data, AggregationBits: bits}}}, meta)
				case forkElectra:
					payload = NewSignedAggregateAttestationAndProofElectraPayload(&ethtypes.SignedAggregateAttestationAndProofElectra{Message: &ethtypes.AggregateAttestationAndProofElectra{AggregatorIndex: 88, Aggregate: &ethtypes.AttestationElectra{Data: data, AggregationBits: bits, CommitteeBits: committeeBits}}}, meta)
				case forkGloas:
					payload = NewSignedAggregateAttestationAndProofGloasPayload(&ethtypes.SignedAggregateAttestationAndProofGloas{Message: &ethtypes.AggregateAttestationAndProofGloas{AggregatorIndex: 88, Aggregate: &ethtypes.AttestationGloas{Data: data, AggregationBits: bits, CommitteeBits: committeeBits}}}, meta)
				case forkPQ:
					payload = NewSignedAggregateAttestationAndProofPQPayload(88, bits, committeeBits, data, meta)
				}

				require.NoError(t, mimicry.processor.HandleHermesEvent(context.Background(), &TraceEvent{Type: TraceEvent_HANDLE_MESSAGE, Topic: topic, PeerID: peerID, Timestamp: time.Now(), Payload: payload}))
				require.Equal(t, vote, uint64(data.GetCommitteeIndex()), "conversion must not mutate original data")

				for _, transport := range []string{"protobuf", "protobuf-vt", "json"} {
					t.Run(transport, func(t *testing.T) {
						decoded := new(xatu.DecoratedEvent)

						switch transport {
						case "protobuf":
							encoded, err := proto.Marshal(captured.DecoratedEvent)
							require.NoError(t, err)
							require.NoError(t, proto.Unmarshal(encoded, decoded))
						case "protobuf-vt":
							encoded, err := captured.MarshalVT()
							require.NoError(t, err)
							require.NoError(t, decoded.UnmarshalVT(encoded))
						case "json":
							encoded, err := protojson.Marshal(captured.DecoratedEvent)
							require.NoError(t, err)
							require.NoError(t, protojson.Unmarshal(encoded, decoded))
						}

						attestation := decoded.GetLibp2PTraceGossipsubAggregateAndProof().GetMessage().GetAggregate().GetData()

						expectedCommittee := uint64(11)
						if fork == forkLegacy {
							expectedCommittee = vote
						}

						require.Equal(t, expectedCommittee, attestation.GetIndex().GetValue())

						batch, ok := aggregateRoute.NewBatch().(route.Snapshotter)
						require.True(t, ok)
						require.NoError(t, batch.FlattenTo(decoded))
						rows := batch.Snapshot()
						require.Len(t, rows, 1)
						require.Equal(t, fmt.Sprint(expectedCommittee), rows[0]["committee_index"])

						if fork == forkGloas || fork == forkPQ {
							require.NotNil(t, attestation.GetOriginalDataIndex())
							require.Equal(t, vote, attestation.GetOriginalDataIndex().GetValue())
							require.Equal(t, vote, rows[0]["attestation_data_index"])
						} else {
							require.Nil(t, attestation.GetOriginalDataIndex())
							require.Nil(t, rows[0]["attestation_data_index"])
						}

						for _, column := range batch.Input() {
							require.Equal(t, 1, column.Data.Rows(), column.Name)
						}

						batch.Reset()
						require.Zero(t, batch.Rows())
					})
				}
			})
		}
	}
}
