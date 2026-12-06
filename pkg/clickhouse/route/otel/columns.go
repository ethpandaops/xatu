package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func register(table route.TableName, eventName xatu.Event_Name, newBatch func() route.ColumnarBatch) {
	r, err := route.NewStaticRoute(table, []xatu.Event_Name{eventName}, newBatch)
	if err != nil {
		route.RecordError(err)

		return
	}

	if err := route.Register(r); err != nil {
		route.RecordError(err)
	}
}

func nullUInt(v *wrapperspb.UInt64Value) chproto.Nullable[uint64] {
	if v == nil {
		return chproto.Nullable[uint64]{}
	}

	return chproto.NewNullable(v.GetValue())
}

func nullDateTime(ns *wrapperspb.UInt64Value) chproto.Nullable[time.Time] {
	if ns == nil {
		return chproto.Nullable[time.Time]{}
	}

	return chproto.NewNullable(route.TelemetryTime(ns))
}

func nullFixed(s string) chproto.Nullable[[]byte] {
	if s == "" {
		return chproto.Nullable[[]byte]{}
	}

	return chproto.NewNullable([]byte(s))
}

func nullString(s string) chproto.Nullable[string] {
	if s == "" {
		return chproto.Nullable[string]{}
	}

	return chproto.NewNullable(s)
}

func nullUInt32(v *wrapperspb.UInt32Value) chproto.Nullable[uint32] {
	if v == nil {
		return chproto.Nullable[uint32]{}
	}

	return chproto.NewNullable(v.GetValue())
}

func pluckColumn[T, C any](items []T, field func(T) C) []C {
	values := make([]C, len(items))
	for i, item := range items {
		values[i] = field(item)
	}

	return values
}
