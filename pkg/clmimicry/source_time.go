package clmimicry

import (
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/timestamp"
)

func traceSourceTime(event *TraceEvent) *xatu.SourceTime {
	identity := timestamp.Identity{Capture: "trace_input." + event.Type}
	if event.SourceClock != nil {
		identity = *event.SourceClock
		if identity.Capture == "" {
			identity.Capture = "trace_input." + event.Type
		}
	}

	return timestamp.Source(event.Timestamp, identity)
}
