package otel

import (
	"github.com/ClickHouse/ch-go/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func nullableUInt(v *wrapperspb.UInt64Value) proto.Nullable[uint64] {
	if v == nil {
		return proto.Null[uint64]()
	}
	return proto.NewNullable(v.Value)
}
func nullableUints(v []uint64, reasons []string) []proto.Nullable[uint64] {
	out := make([]proto.Nullable[uint64], len(v))
	for i, n := range v {
		if i >= len(reasons) || reasons[i] != "" {
			out[i] = proto.Null[uint64]()
		} else {
			out[i] = proto.NewNullable(n)
		}
	}
	return out
}
func boolByte(v bool) uint8 {
	if v {
		return 1
	}
	return 0
}
