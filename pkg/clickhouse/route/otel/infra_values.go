package otel

import (
	"github.com/ClickHouse/ch-go/proto"
)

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
