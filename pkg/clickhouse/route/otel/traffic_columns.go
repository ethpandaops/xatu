package otel

import (
	"github.com/ClickHouse/ch-go/proto"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/traffic"
)

func trafficNullable(v any) proto.Nullable[uint64] {
	n, err := traffic.Uint(v)
	if err != nil {
		return proto.Nullable[uint64]{}
	}

	return proto.NewNullable(n)
}
