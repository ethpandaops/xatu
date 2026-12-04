package clmimicry

import (
	"context"
	"fmt"
	"testing"
	"time"

	"github.com/OffchainLabs/go-bitfield"
	enginev1 "github.com/OffchainLabs/prysm/v7/proto/engine/v1"
	ethtypes "github.com/OffchainLabs/prysm/v7/proto/prysm/v1alpha1"
	"github.com/libp2p/go-libp2p/core/peer"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

const (
	legacyMessageSize  = 777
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
	zero, compressed, uncompressed := uint32(0), uint32(84), uint32(100)
	cache, fallback := "snappy_cache", "decompressed_fallback"

	return map[string]TraceEventPayloadMetaData{
		"absent":            {MsgSize: legacyMessageSize},
		"zero":              {MsgSize: legacyMessageSize, MsgSizeCompressed: &zero, MsgSizeUncompressed: &zero},
		"measured":          {MsgSize: legacyMessageSize, MsgSizeCompressed: &compressed, MsgSizeUncompressed: &uncompressed, MsgSizeSource: &cache},
		"uncompressed_only": {MsgSize: legacyMessageSize, MsgSizeUncompressed: &uncompressed, MsgSizeSource: &fallback},
	}
}

func requireOptionalUInt32(t *testing.T, expected *uint32, actual *wrapperspb.UInt32Value) {
	t.Helper()

	if expected == nil {
		require.Nil(t, actual)

		return
	}

	require.NotNil(t, actual)
	require.Equal(t, *expected, actual.GetValue())
}

func assertSizeFields(t *testing.T, meta TraceEventPayloadMetaData, actual sizeFields) {
	t.Helper()

	require.Equal(t, uint32(legacyMessageSize), actual.GetMessageSize().GetValue())
	requireOptionalUInt32(t, meta.MsgSizeCompressed, actual.GetMessageSizeCompressed())
	requireOptionalUInt32(t, meta.MsgSizeUncompressed, actual.GetMessageSizeUncompressed())

	if meta.MsgSizeSource == nil {
		require.Nil(t, actual.GetMessageSizeSource())
	} else {
		require.Equal(t, *meta.MsgSizeSource, actual.GetMessageSizeSource().GetValue())
	}
}

func TestBlockMessageSizesAllForks(t *testing.T) {
	mimicry, _ := newPartialTestMimicry(t, EventConfig{})

	for name, meta := range sizeCases() {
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
				assertSizeFields(t, meta, extra)
			})
		}
	}
}

func TestGossipMessageSizes(t *testing.T) {
	peerID, err := peer.Decode(examplePeerID)
	require.NoError(t, err)

	for name, base := range sizeCases() {
		for _, kind := range []string{sizeBlock, "phase0", "electra", "gloas", "pq", sizeEnvelope} {
			t.Run(name+"/"+kind, func(t *testing.T) {
				mimicry, sink := newPartialTestMimicry(t, EventConfig{GossipSubBeaconBlockEnabled: true, GossipSubAggregateAndProofEnabled: true, GossipSubExecutionPayloadEnvelopeEnabled: true})
				mimicry.processor.metaProvider = staticMetaProvider{}
				captured := expectSingleEvent(sink)
				meta := base
				meta.PeerID, meta.MsgID = peerID.String(), "sizes"
				meta.Topic = sizeAggregateTopic
				data := pqTestAttestationData(301)
				bits, committees := bitfield.NewBitlist(2), bitfield.NewBitvector64()
				committees.SetBitAt(1, true)

				var payload any

				switch kind {
				case sizeBlock:
					meta.Topic = "/eth2/9ab4e0f1/beacon_block/ssz_snappy"
					payload = NewPQBlockPayload([32]byte{1}, 301, 1, &meta)
				case "phase0":
					payload = NewSignedAggregateAttestationAndProofPayload(&ethtypes.SignedAggregateAttestationAndProof{Message: &ethtypes.AggregateAttestationAndProof{Aggregate: &ethtypes.Attestation{Data: data, AggregationBits: bits}}}, &meta)
				case "electra":
					payload = NewSignedAggregateAttestationAndProofElectraPayload(&ethtypes.SignedAggregateAttestationAndProofElectra{Message: &ethtypes.AggregateAttestationAndProofElectra{Aggregate: &ethtypes.AttestationElectra{Data: data, AggregationBits: bits, CommitteeBits: committees}}}, &meta)
				case "gloas":
					payload = NewSignedAggregateAttestationAndProofGloasPayload(&ethtypes.SignedAggregateAttestationAndProofGloas{Message: &ethtypes.AggregateAttestationAndProofGloas{Aggregate: &ethtypes.AttestationGloas{Data: data, AggregationBits: bits, CommitteeBits: committees}}}, &meta)
				case "pq":
					payload = NewSignedAggregateAttestationAndProofPQPayload(1, bits, committees, data, &meta)
				case sizeEnvelope:
					meta.Topic = "/eth2/9ab4e0f1/execution_payload/ssz_snappy"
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
			})
		}
	}
}
