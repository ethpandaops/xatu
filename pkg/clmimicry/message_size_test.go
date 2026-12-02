package clmimicry

import (
	"context"
	"encoding/json"
	"fmt"
	"math"
	"testing"
	"time"

	"github.com/OffchainLabs/go-bitfield"
	enginev1 "github.com/OffchainLabs/prysm/v7/proto/engine/v1"
	ethtypes "github.com/OffchainLabs/prysm/v7/proto/prysm/v1alpha1"
	"github.com/libp2p/go-libp2p/core/peer"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	_ "github.com/ethpandaops/xatu/pkg/clickhouse/route/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const (
	sizeLegacy         = "legacy"
	sizeBlock          = "block"
	sizeEnvelope       = "envelope"
	sizeAggregateTopic = "/eth2/9ab4e0f1/beacon_aggregate_and_proof/ssz_snappy"
)

type sizeFields interface {
	GetMessageSize() *wrapperspb.UInt32Value
	GetMessageSizeCompressed() *wrapperspb.UInt32Value
	GetMessageSizeUncompressed() *wrapperspb.UInt32Value
	GetMessageSizeSource() *wrapperspb.StringValue
}

func sizeCases() map[string]TraceEventPayloadMetaData {
	zero, compressed, uncompressed, maximum := uint32(0), uint32(84), uint32(100), uint32(math.MaxUint32)
	cache, fallback := "snappy_cache", "decompressed_fallback"

	return map[string]TraceEventPayloadMetaData{
		sizeLegacy:          {},
		"zero":              {MsgSizeCompressed: &zero, MsgSizeUncompressed: &zero},
		"known":             {MsgSizeCompressed: &compressed, MsgSizeUncompressed: &uncompressed, MsgSizeSource: &cache},
		"uncompressed_only": {MsgSizeUncompressed: &uncompressed, MsgSizeSource: &fallback},
		"compressed_only":   {MsgSizeCompressed: &compressed},
		"maximum":           {MsgSizeCompressed: &maximum, MsgSizeUncompressed: &maximum},
	}
}

func assertSizeFields(t *testing.T, meta TraceEventPayloadMetaData, actual sizeFields) {
	t.Helper()
	require.Equal(t, uint32(meta.MsgSize), actual.GetMessageSize().GetValue())
	c, u, s := meta.protoMessageSizes()
	require.True(t, proto.Equal(c, actual.GetMessageSizeCompressed()))
	require.True(t, proto.Equal(u, actual.GetMessageSizeUncompressed()))
	require.True(t, proto.Equal(s, actual.GetMessageSizeSource()))
}

func assertSizeTransport(t *testing.T, meta TraceEventPayloadMetaData, event *xatu.DecoratedEvent, table string) {
	t.Helper()

	encoded, err := proto.Marshal(event)
	require.NoError(t, err)

	decoded := new(xatu.DecoratedEvent)
	require.NoError(t, proto.Unmarshal(encoded, decoded))

	routes, err := route.All()
	require.NoError(t, err)

	for _, r := range routes {
		if r.TableName() != table {
			continue
		}

		batch, ok := r.NewBatch().(route.Snapshotter)
		require.True(t, ok)
		require.NoError(t, batch.FlattenTo(decoded))
		rows := batch.Snapshot()
		require.Len(t, rows, 1)

		for name, expected := range map[string]*uint32{"message_size_compressed": meta.MsgSizeCompressed, "message_size_uncompressed": meta.MsgSizeUncompressed} {
			if expected == nil {
				require.Nil(t, rows[0][name])
			} else {
				require.Equal(t, *expected, rows[0][name])
			}
		}

		if meta.MsgSizeSource == nil {
			require.Nil(t, rows[0]["message_size_source"])
		} else {
			require.Equal(t, *meta.MsgSizeSource, rows[0]["message_size_source"])
		}

		return
	}

	t.Fatalf("route %s not found", table)
}

func TestBlockMessageSizesAllForks(t *testing.T) {
	mimicry, _ := newPartialTestMimicry(t, EventConfig{})

	for name, meta := range sizeCases() {
		meta.MsgSize = 777 // Deliberately differs from typed lengths: never infer or overwrite.

		payloads := []any{
			&TraceEventPhase0Block{TraceEventPayloadMetaData: meta},
			&TraceEventAltairBlock{TraceEventPayloadMetaData: meta},
			&TraceEventBellatrixBlock{TraceEventPayloadMetaData: meta},
			&TraceEventCapellaBlock{TraceEventPayloadMetaData: meta},
			&TraceEventDenebBlock{TraceEventPayloadMetaData: meta},
			&TraceEventElectraBlock{TraceEventPayloadMetaData: meta},
			&TraceEventFuluBlock{TraceEventPayloadMetaData: meta},
			&TraceEventGloasBlock{TraceEventPayloadMetaData: meta},
			&TraceEventPQBlock{TraceEventPayloadMetaData: meta},
		}
		for _, payload := range payloads {
			t.Run(fmt.Sprintf("%s/%T", name, payload), func(t *testing.T) {
				extra, err := mimicry.processor.createAdditionalGossipSubBeaconBlockData(payload, 123, &TraceEvent{Timestamp: time.Now()})
				require.NoError(t, err)
				encoded, err := proto.Marshal(extra)
				require.NoError(t, err)

				decoded := new(xatu.ClientMeta_AdditionalLibP2PTraceGossipSubBeaconBlockData)
				require.NoError(t, proto.Unmarshal(encoded, decoded))
				assertSizeFields(t, meta, decoded)
			})
		}
	}
}

func TestGossipMessageSizesToStorage(t *testing.T) {
	peerID, err := peer.Decode(examplePeerID)
	require.NoError(t, err)

	for name, base := range sizeCases() {
		for _, kind := range []string{sizeBlock, sizeLegacy, "electra", "gloas", "pq", sizeEnvelope} {
			t.Run(name+"/"+kind, func(t *testing.T) {
				mimicry, sink := newPartialTestMimicry(t, EventConfig{GossipSubBeaconBlockEnabled: true, GossipSubAggregateAndProofEnabled: true, GossipSubExecutionPayloadEnvelopeEnabled: true})
				mimicry.processor.metaProvider = staticMetaProvider{}
				captured := expectSingleEvent(sink)
				meta := base
				meta.PeerID, meta.MsgID, meta.MsgSize = peerID.String(), "sizes", 777
				meta.Topic = sizeAggregateTopic
				table := "libp2p_gossipsub_aggregate_and_proof"
				data := pqTestAttestationData(301)
				bits, committees := bitfield.NewBitlist(2), bitfield.NewBitvector64()
				committees.SetBitAt(1, true)

				var payload any

				switch kind {
				case sizeBlock:
					meta.Topic = "/eth2/9ab4e0f1/beacon_block/ssz_snappy"
					table = "libp2p_gossipsub_beacon_block"
					payload = NewPQBlockPayload([32]byte{1}, 301, 1, &meta)
				case sizeLegacy:
					payload = NewSignedAggregateAttestationAndProofPayload(&ethtypes.SignedAggregateAttestationAndProof{Message: &ethtypes.AggregateAttestationAndProof{Aggregate: &ethtypes.Attestation{Data: data, AggregationBits: bits}}}, &meta)
				case "electra":
					payload = NewSignedAggregateAttestationAndProofElectraPayload(&ethtypes.SignedAggregateAttestationAndProofElectra{Message: &ethtypes.AggregateAttestationAndProofElectra{Aggregate: &ethtypes.AttestationElectra{Data: data, AggregationBits: bits, CommitteeBits: committees}}}, &meta)
				case "gloas":
					payload = NewSignedAggregateAttestationAndProofGloasPayload(&ethtypes.SignedAggregateAttestationAndProofGloas{Message: &ethtypes.AggregateAttestationAndProofGloas{Aggregate: &ethtypes.AttestationGloas{Data: data, AggregationBits: bits, CommitteeBits: committees}}}, &meta)
				case "pq":
					payload = NewSignedAggregateAttestationAndProofPQPayload(1, bits, committees, data, &meta)
				case sizeEnvelope:
					meta.Topic = "/eth2/9ab4e0f1/execution_payload/ssz_snappy"
					table = "libp2p_gossipsub_execution_payload_envelope"
					payload = NewExecutionPayloadEnvelopePayload(&ethtypes.SignedExecutionPayloadEnvelope{Message: &ethtypes.ExecutionPayloadEnvelope{BuilderIndex: 1, BeaconBlockRoot: make([]byte, 32), Payload: &enginev1.ExecutionPayloadGloas{SlotNumber: 301, BlockHash: make([]byte, 32), StateRoot: make([]byte, 32)}}}, &meta)
				}

				require.NoError(t, mimicry.processor.HandleHermesEvent(context.Background(), &TraceEvent{Type: TraceEvent_HANDLE_MESSAGE, Topic: meta.Topic, PeerID: peerID, Timestamp: time.Now(), Payload: payload}))

				client := captured.GetMeta().GetClient()

				switch kind {
				case sizeBlock:
					assertSizeFields(t, meta, client.GetLibp2PTraceGossipsubBeaconBlock())
				case sizeEnvelope:
					assertSizeFields(t, meta, client.GetLibp2PTraceGossipsubExecutionPayloadEnvelope())
				default:
					assertSizeFields(t, meta, client.GetLibp2PTraceGossipsubAggregateAndProof())
				}

				assertSizeTransport(t, meta, captured.DecoratedEvent, table)
			})
		}
	}
}

func TestMessageSizeMetadataCompatibility(t *testing.T) {
	var legacy TraceEventPayloadMetaData
	require.NoError(t, json.Unmarshal([]byte(`{"MsgSize":123}`), &legacy))
	c, u, s := legacy.protoMessageSizes()
	require.Nil(t, c)
	require.Nil(t, u)
	require.Nil(t, s)

	for name, meta := range sizeCases() {
		t.Run(name, func(t *testing.T) {
			encoded, err := json.Marshal(meta)
			require.NoError(t, err)

			var decoded TraceEventPayloadMetaData
			require.NoError(t, json.Unmarshal(encoded, &decoded))
			require.Equal(t, meta, decoded)
		})
	}
	// JSON cannot wrap an out-of-range length into a valid uint32 measurement.
	require.Error(t, json.Unmarshal([]byte(`{"MsgSizeCompressed":4294967296}`), &legacy))
	require.Error(t, json.Unmarshal([]byte(`{"MsgSizeUncompressed":-1}`), &legacy))

	meta := sizeCases()["known"]
	c, u, s = meta.protoMessageSizes()
	*meta.MsgSizeCompressed, *meta.MsgSizeUncompressed, *meta.MsgSizeSource = 1, 2, "changed"

	require.Equal(t, uint32(84), c.GetValue())
	require.Equal(t, uint32(100), u.GetValue())
	require.Equal(t, "snappy_cache", s.GetValue())
}
