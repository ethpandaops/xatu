package libp2p

import (
	"testing"

	ch "github.com/ClickHouse/ch-go/proto"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func TestMessageSizeProvenance(t *testing.T) {
	cases := []struct {
		name  string
		sizes *xatu.GossipMessageSize
	}{
		{"legacy_unknown", nil},
		{"cache_hit", &xatu.GossipMessageSize{CompressedBytes: wrapperspb.UInt32(20), UncompressedBytes: wrapperspb.UInt32(100), Source: "snappy_cache"}},
		{"cache_miss", &xatu.GossipMessageSize{UncompressedBytes: wrapperspb.UInt32(100), Source: "decompressed_fallback"}},
		{"known_zero", &xatu.GossipMessageSize{CompressedBytes: wrapperspb.UInt32(0), UncompressedBytes: wrapperspb.UInt32(0), Source: "snappy_cache"}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			t.Run("beacon_block", func(t *testing.T) {
				event := &xatu.DecoratedEvent{Meta: &xatu.Meta{Client: &xatu.ClientMeta{AdditionalData: &xatu.ClientMeta_Libp2PTraceGossipsubBeaconBlock{Libp2PTraceGossipsubBeaconBlock: &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubBeaconBlockData{MessageSize: wrapperspb.UInt32(123), MessageSizeProvenance: tc.sizes}}}}}

				data, err := proto.Marshal(event)
				if err != nil {
					t.Fatal(err)
				}

				var decoded xatu.DecoratedEvent
				if err = proto.Unmarshal(data, &decoded); err != nil {
					t.Fatal(err)
				}

				b := newlibp2pGossipsubBeaconBlockBatch()
				b.appendClientAdditionalData(&decoded)
				assertSizeColumn(t, b.MessageSizeCompressed, tc.sizes.GetCompressedBytes())
				assertSizeColumn(t, b.MessageSizeUncompressed, tc.sizes.GetUncompressedBytes())

				if got := b.MessageSizeSource.Row(0); got != tc.sizes.GetSource() {
					t.Fatalf("source = %q", got)
				}

				if got := b.MessageSize.Row(0); got != 123 {
					t.Fatalf("legacy size changed: %d", got)
				}
			})
			t.Run("aggregate_and_proof", func(t *testing.T) {
				event := &xatu.DecoratedEvent{Meta: &xatu.Meta{Client: &xatu.ClientMeta{AdditionalData: &xatu.ClientMeta_Libp2PTraceGossipsubAggregateAndProof{Libp2PTraceGossipsubAggregateAndProof: &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubAggregateAndProofData{MessageSize: wrapperspb.UInt32(123), MessageSizeProvenance: tc.sizes}}}}}

				data, err := proto.Marshal(event)
				if err != nil {
					t.Fatal(err)
				}

				var decoded xatu.DecoratedEvent
				if err = proto.Unmarshal(data, &decoded); err != nil {
					t.Fatal(err)
				}

				b := newlibp2pGossipsubAggregateAndProofBatch()
				b.appendClientAdditionalData(&decoded)
				assertSizeColumn(t, b.MessageSizeCompressed, tc.sizes.GetCompressedBytes())
				assertSizeColumn(t, b.MessageSizeUncompressed, tc.sizes.GetUncompressedBytes())

				if got := b.MessageSizeSource.Row(0); got != tc.sizes.GetSource() {
					t.Fatalf("source = %q", got)
				}

				if got := b.MessageSize.Row(0); got != 123 {
					t.Fatalf("legacy size changed: %d", got)
				}
			})
			t.Run("execution_payload_envelope", func(t *testing.T) {
				event := &xatu.DecoratedEvent{Meta: &xatu.Meta{Client: &xatu.ClientMeta{AdditionalData: &xatu.ClientMeta_Libp2PTraceGossipsubExecutionPayloadEnvelope{Libp2PTraceGossipsubExecutionPayloadEnvelope: &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubExecutionPayloadEnvelopeData{MessageSize: wrapperspb.UInt32(123), MessageSizeProvenance: tc.sizes}}}}}

				data, err := proto.Marshal(event)
				if err != nil {
					t.Fatal(err)
				}

				var decoded xatu.DecoratedEvent
				if err = proto.Unmarshal(data, &decoded); err != nil {
					t.Fatal(err)
				}

				b := newlibp2pGossipsubExecutionPayloadEnvelopeBatch()
				b.appendClientAdditionalData(&decoded)
				assertSizeColumn(t, b.MessageSizeCompressed, tc.sizes.GetCompressedBytes())
				assertSizeColumn(t, b.MessageSizeUncompressed, tc.sizes.GetUncompressedBytes())

				if got := b.MessageSizeSource.Row(0); got != tc.sizes.GetSource() {
					t.Fatalf("source = %q", got)
				}

				if got := b.MessageSize.Row(0); got != 123 {
					t.Fatalf("legacy size changed: %d", got)
				}
			})
		})
	}
}
func assertSizeColumn(t *testing.T, column *ch.ColNullable[uint32], want *wrapperspb.UInt32Value) {
	t.Helper()

	if column.Rows() != 1 {
		t.Fatalf("rows = %d", column.Rows())
	}

	got := column.Row(0)
	if got.Set != (want != nil) {
		t.Fatalf("presence = %v, want %v", got.Set, want != nil)
	}

	if want != nil && got.Value != want.GetValue() {
		t.Fatalf("value = %d, want %d", got.Value, want.GetValue())
	}
}
