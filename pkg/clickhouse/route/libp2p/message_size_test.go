package libp2p

import (
	"testing"

	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route/testfixture"
	ethv1 "github.com/ethpandaops/xatu/pkg/proto/eth/v1"
	libp2ppb "github.com/ethpandaops/xatu/pkg/proto/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/libp2p/gossipsub"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const (
	colMessageSize             = "message_size"
	colMessageSizeCompressed   = "message_size_compressed"
	colMessageSizeUncompressed = "message_size_uncompressed"
	colMessageSizeSource       = "message_size_source"
)

type messageSizeFields struct {
	size, compressed, uncompressed *wrapperspb.UInt32Value
	source                         *wrapperspb.StringValue
}

func messageSizeEvents(f messageSizeFields) map[string]struct {
	batch route.ColumnarBatch
	event *xatu.DecoratedEvent
} {
	peer := &libp2ppb.TraceEventMetadata{PeerId: wrapperspb.String("16Uiu2HAmPeer1")}
	event := func(name xatu.Event_Name, client *xatu.ClientMeta) *xatu.DecoratedEvent {
		return &xatu.DecoratedEvent{
			Event: &xatu.Event{Name: name, DateTime: testfixture.TS(), Id: testfixture.SnapshotID},
			Meta:  testfixture.MetaWithAdditional(client),
		}
	}

	block := event(xatu.Event_LIBP2P_TRACE_GOSSIPSUB_BEACON_BLOCK, &xatu.ClientMeta{
		AdditionalData: &xatu.ClientMeta_Libp2PTraceGossipsubBeaconBlock{
			Libp2PTraceGossipsubBeaconBlock: &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubBeaconBlockData{
				Slot: testfixture.SlotEpochAdditional(), Epoch: testfixture.EpochAdditional(),
				WallclockSlot: testfixture.WallclockSlotAdditional(), WallclockEpoch: testfixture.WallclockEpochAdditional(),
				Propagation: testfixture.PropagationAdditional(), Metadata: peer,
				MessageSize: f.size, MessageSizeCompressed: f.compressed,
				MessageSizeUncompressed: f.uncompressed, MessageSizeSource: f.source,
			},
		},
	})
	block.Data = &xatu.DecoratedEvent_Libp2PTraceGossipsubBeaconBlock{
		Libp2PTraceGossipsubBeaconBlock: &gossipsub.BeaconBlock{ProposerIndex: wrapperspb.UInt64(42)},
	}

	aggregate := event(xatu.Event_LIBP2P_TRACE_GOSSIPSUB_AGGREGATE_AND_PROOF, &xatu.ClientMeta{
		AdditionalData: &xatu.ClientMeta_Libp2PTraceGossipsubAggregateAndProof{
			Libp2PTraceGossipsubAggregateAndProof: &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubAggregateAndProofData{
				Slot: testfixture.SlotEpochAdditional(), Epoch: testfixture.EpochAdditional(),
				WallclockSlot: testfixture.WallclockSlotAdditional(), WallclockEpoch: testfixture.WallclockEpochAdditional(),
				Propagation: testfixture.PropagationAdditional(), Metadata: peer,
				MessageSize: f.size, MessageSizeCompressed: f.compressed,
				MessageSizeUncompressed: f.uncompressed, MessageSizeSource: f.source,
			},
		},
	})
	aggregate.Data = &xatu.DecoratedEvent_Libp2PTraceGossipsubAggregateAndProof{
		Libp2PTraceGossipsubAggregateAndProof: &ethv1.SignedAggregateAttestationAndProofV2{},
	}

	envelope := event(libp2pGossipsubExecutionPayloadEnvelopeEventNames[0], &xatu.ClientMeta{
		AdditionalData: &xatu.ClientMeta_Libp2PTraceGossipsubExecutionPayloadEnvelope{
			Libp2PTraceGossipsubExecutionPayloadEnvelope: &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubExecutionPayloadEnvelopeData{
				Slot: testfixture.SlotEpochAdditional(), Epoch: testfixture.EpochAdditional(),
				WallclockSlot: testfixture.WallclockSlotAdditional(), WallclockEpoch: testfixture.WallclockEpochAdditional(),
				Propagation: testfixture.PropagationAdditional(), Metadata: peer,
				MessageSize: f.size, MessageSizeCompressed: f.compressed,
				MessageSizeUncompressed: f.uncompressed, MessageSizeSource: f.source,
			},
		},
	})
	envelope.Data = &xatu.DecoratedEvent_Libp2PTraceGossipsubExecutionPayloadEnvelope{
		Libp2PTraceGossipsubExecutionPayloadEnvelope: &gossipsub.ExecutionPayloadEnvelope{
			Slot: wrapperspb.UInt64(100), BuilderIndex: wrapperspb.UInt64(7),
			BeaconBlockRoot: wrapperspb.String(repeatHex("6a", 32)), BlockHash: wrapperspb.String(repeatHex("7b", 32)),
			StateRoot: wrapperspb.String(repeatHex("8c", 32)),
		},
	}

	return map[string]struct {
		batch route.ColumnarBatch
		event *xatu.DecoratedEvent
	}{
		"libp2p_gossipsub_beacon_block":               {newlibp2pGossipsubBeaconBlockBatch(), block},
		"libp2p_gossipsub_aggregate_and_proof":        {newlibp2pGossipsubAggregateAndProofBatch(), aggregate},
		"libp2p_gossipsub_execution_payload_envelope": {newlibp2pGossipsubExecutionPayloadEnvelopeBatch(), envelope},
	}
}

func TestMessageSizeColumns(t *testing.T) {
	cases := []struct {
		name   string
		fields messageSizeFields
		want   map[string]any
	}{
		{
			name:   "older producer",
			fields: messageSizeFields{size: wrapperspb.UInt32(100)},
			want: map[string]any{
				colMessageSize: uint32(100), colMessageSizeCompressed: nil,
				colMessageSizeUncompressed: nil, colMessageSizeSource: nil,
			},
		},
		{
			name: "snappy cache with a measured zero",
			fields: messageSizeFields{
				size: wrapperspb.UInt32(0), compressed: wrapperspb.UInt32(0),
				uncompressed: wrapperspb.UInt32(84), source: wrapperspb.String("snappy_cache"),
			},
			want: map[string]any{
				colMessageSize: uint32(0), colMessageSizeCompressed: uint32(0),
				colMessageSizeUncompressed: uint32(84), colMessageSizeSource: "snappy_cache",
			},
		},
		{
			name: "decompressed fallback",
			fields: messageSizeFields{
				size: wrapperspb.UInt32(100), uncompressed: wrapperspb.UInt32(100),
				source: wrapperspb.String("decompressed_fallback"),
			},
			want: map[string]any{
				colMessageSize: uint32(100), colMessageSizeCompressed: nil,
				colMessageSizeUncompressed: uint32(100), colMessageSizeSource: "decompressed_fallback",
			},
		},
	}

	for _, tc := range cases {
		for table, tb := range messageSizeEvents(tc.fields) {
			t.Run(tc.name+"/"+table, func(t *testing.T) {
				testfixture.AssertSnapshot(t, tb.batch, tb.event, 1, tc.want)
			})
		}
	}
}
