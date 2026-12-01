package route

import (
	"time"

	"github.com/ClickHouse/ch-go/proto"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// SourceOriginalTime is pre-adjustment input, not necessarily raw host time.
// Consumers must require meta_source_time_basis=system_wall before a host-clock join.
func SourceOriginalTime(event *xatu.DecoratedEvent) proto.Nullable[time.Time] {
	if at := event.GetEvent().GetSourceTime().GetOriginalDateTime(); at != nil {
		return proto.NewNullable(at.AsTime())
	}

	return proto.Nullable[time.Time]{}
}

// SourceCorrectedTime preserves the exact existing wire timestamp before legacy
// DateTime64(3) truncation. Old producers do not acquire guessed provenance.
func SourceCorrectedTime(event *xatu.DecoratedEvent) proto.Nullable[time.Time] {
	if event.GetEvent().GetSourceTime() != nil && event.GetEvent().GetDateTime() != nil {
		return proto.NewNullable(event.GetEvent().GetDateTime().AsTime())
	}

	return proto.Nullable[time.Time]{}
}

func SourceTimeBasis(event *xatu.DecoratedEvent) proto.Nullable[string] {
	source := event.GetEvent().GetSourceTime()
	if source == nil {
		return proto.Nullable[string]{}
	}

	basis := "unknown"

	switch source.GetBasis() {
	case xatu.SourceTime_SYSTEM_WALL:
		basis = "system_wall"
	case xatu.SourceTime_EXTERNAL_UNKNOWN:
		basis = "external_unknown"
	case xatu.SourceTime_DERIVED:
		basis = "derived"
	default: // Unspecified and future bases are not known raw wall-clock time.
	}

	return proto.NewNullable(basis)
}

func SourceTimePrecision(event *xatu.DecoratedEvent) proto.Nullable[uint64] {
	if p := event.GetEvent().GetSourceTime().GetPrecisionNs(); p != nil {
		return proto.NewNullable(p.GetValue())
	}

	return proto.Nullable[uint64]{}
}

// SourceIdentityString keeps missing identity distinct from a known value.
func SourceIdentityString(value string) proto.Nullable[string] {
	if value == "" {
		return proto.Nullable[string]{}
	}

	return proto.NewNullable(value)
}
