package sentry

import (
	"context"
	"fmt"
	"time"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/timestamp"
)

func (s *Sentry) currentClockDrift() time.Duration {
	return time.Duration(s.clockDrift.Load())
}

// sourceTime describes this sentry's callback clock, not the beacon node's
// original network receipt. The process identity resolves through deployment
// metadata when an operator host identity is unavailable.
func (s *Sentry) sourceTime(raw time.Time) *xatu.SourceTime {
	return timestamp.Source(raw, timestamp.Identity{
		ClockID: "process:" + s.id.String(), ProcessID: s.id.String(),
		HostID: s.Config.SourceHostID, Basis: xatu.SourceTime_SYSTEM_WALL,
		PrecisionNs: 1, Capture: "sentry.sse_callback",
	})
}

func (s *Sentry) handleSourceEvent(ctx context.Context, event *xatu.DecoratedEvent, raw time.Time) error {
	if event == nil || event.GetEvent() == nil {
		return fmt.Errorf("missing decorated event")
	}

	event.Event.SourceTime = s.sourceTime(raw)

	return s.handleNewDecoratedEvent(ctx, event)
}
