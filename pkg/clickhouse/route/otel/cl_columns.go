package otel

import (
	"encoding/json"
	"math"
	"strconv"
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"
)

// All values have passed the CL schema before reaching these projections.
// Absent/missing values stay nullable; the full missing marker remains in JSON.
func clGet(value any, path ...string) any {
	for _, key := range path {
		m, ok := value.(map[string]any)
		if !ok {
			return nil
		}

		value = m[key]
	}

	return value
}
func clText(value any) string {
	s, _ := value.(string)

	return s
}
func clUInt(value any) chproto.Nullable[uint64] {
	var str string

	switch value := value.(type) {
	case string:
		str = value
	case json.Number:
		str = value.String()
	default:
		return chproto.Nullable[uint64]{}
	}

	n, err := strconv.ParseUint(str, 10, 64)
	if err != nil {
		return chproto.Nullable[uint64]{}
	}

	return chproto.NewNullable(n)
}
func appendCLPoint(value any, utc *chproto.ColNullable[time.Time], mono *chproto.ColNullable[uint64], missing *chproto.ColStr) {
	point, _ := value.(map[string]any)
	if ns := clUInt(point["unix_ns"]); ns.Set && ns.Value <= math.MaxInt64 {
		utc.Append(chproto.NewNullable(time.Unix(0, int64(ns.Value)).UTC()))
	} else {
		utc.Append(chproto.Nullable[time.Time]{})
	}

	mono.Append(clUInt(point["mono_ns"]))
	missing.Append(clText(point["missing"]))
}
