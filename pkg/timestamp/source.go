// Package timestamp preserves source clock ownership without changing clock policy.
package timestamp

import (
	"fmt"
	"time"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

// Identity describes the clock that supplied a timestamp, not the collector.
// Empty identity fields are unknown. ClockID can reference a versioned deployment
// manifest; HostID must not be guessed from a container hostname or remote peer.
type Identity struct {
	ClockID     string                `yaml:"clockId" json:"clockId"`
	ProcessID   string                `yaml:"processId" json:"processId"`
	HostID      string                `yaml:"hostId" json:"hostId"`
	Basis       xatu.SourceTime_Basis `yaml:"-" json:"-"`
	PrecisionNs uint64                `yaml:"precisionNs" json:"precisionNs"`
	Capture     string                `yaml:"capture" json:"capture"`
}

// Source snapshots identity by value. The returned message belongs to this event;
// callers must not update it when clock corrections or deployment metadata change.
//
//nolint:gocritic // Copy the small identity by value so the event owns an immutable snapshot.
func Source(original time.Time, identity Identity) *xatu.SourceTime {
	basis := identity.Basis
	if basis == xatu.SourceTime_BASIS_UNSPECIFIED {
		basis = xatu.SourceTime_EXTERNAL_UNKNOWN
	}

	source := &xatu.SourceTime{
		OriginalDateTime: timestamppb.New(original),
		Basis:            basis,
		ClockId:          identity.ClockID,
		ProcessId:        identity.ProcessID,
		HostId:           identity.HostID,
		Capture:          identity.Capture,
	}
	if identity.PrecisionNs != 0 {
		source.PrecisionNs = wrapperspb.UInt64(identity.PrecisionNs)
	}

	return source
}

// Validate checks only the additive source-time contract. Old events are valid
// without it. Both timestamps must fit the exact nanosecond storage representation.
func Validate(event *xatu.Event) error {
	source := event.GetSourceTime()
	if source == nil {
		return nil
	}

	for name, at := range map[string]*timestamppb.Timestamp{
		"source original_date_time":  source.GetOriginalDateTime(),
		"source corrected date_time": event.GetDateTime(),
	} {
		if at == nil {
			return fmt.Errorf("missing %s", name)
		}

		if err := at.CheckValid(); err != nil {
			return fmt.Errorf("invalid %s: %w", name, err)
		}

		t := at.AsTime()
		if !time.Unix(0, t.UnixNano()).Equal(t) {
			return fmt.Errorf("%s is outside signed nanosecond range", name)
		}
	}

	if source.GetPrecisionNs() != nil && source.GetPrecisionNs().GetValue() == 0 {
		return fmt.Errorf("source precision must be positive or absent")
	}

	switch source.GetBasis() {
	case xatu.SourceTime_BASIS_UNSPECIFIED, xatu.SourceTime_SYSTEM_WALL,
		xatu.SourceTime_EXTERNAL_UNKNOWN, xatu.SourceTime_DERIVED:
	default:
		return fmt.Errorf("unknown source time basis %d", source.GetBasis())
	}

	return nil
}
