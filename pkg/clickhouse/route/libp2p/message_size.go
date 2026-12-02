package libp2p

import (
	"github.com/ClickHouse/ch-go/proto"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// No inference from legacy message_size: existing producers used different encodings.
func appendGossipMessageSize(compressed, uncompressed *proto.ColNullable[uint32], source *proto.ColStr, sizes *xatu.GossipMessageSize) {
	if v := sizes.GetCompressedBytes(); v != nil {
		compressed.Append(proto.NewNullable(v.GetValue()))
	} else {
		compressed.Append(proto.Null[uint32]())
	}

	if v := sizes.GetUncompressedBytes(); v != nil {
		uncompressed.Append(proto.NewNullable(v.GetValue()))
	} else {
		uncompressed.Append(proto.Null[uint32]())
	}

	source.Append(sizes.GetSource())
}
