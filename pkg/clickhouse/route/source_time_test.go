package route

import (
	"testing"
	"time"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/timestamp"
	"google.golang.org/protobuf/types/known/timestamppb"
)

func TestSourceTimeNullAndEpochZero(t *testing.T) {
	for _, event := range []*xatu.DecoratedEvent{nil, {}, {Event: &xatu.Event{DateTime: timestamppb.Now()}}} {
		if SourceOriginalTime(event).Set || SourceCorrectedTime(event).Set || SourceTimePrecision(event).Set || SourceTimeBasis(event).Set {
			t.Fatal("absent source metadata became a value")
		}
	}

	raw := time.Unix(0, 0).UTC()

	e := &xatu.DecoratedEvent{Event: &xatu.Event{DateTime: timestamppb.New(raw.Add(-123)), SourceTime: timestamp.Source(raw, timestamp.Identity{Basis: xatu.SourceTime_SYSTEM_WALL, PrecisionNs: 1000000})}}
	if at := SourceOriginalTime(e); !at.Set || !at.Value.Equal(raw) {
		t.Fatalf("known epoch zero: %v", at)
	}

	if at := SourceCorrectedTime(e); !at.Set || at.Value.UnixNano() != -123 {
		t.Fatalf("exact negative corrected time: %v", at)
	}

	if SourceTimeBasis(e).Value != "system_wall" || SourceTimePrecision(e).Value != 1000000 {
		t.Fatal("source metadata lost")
	}

	if SourceIdentityString("").Set || !SourceIdentityString("host").Set {
		t.Fatal("identity presence")
	}
}
