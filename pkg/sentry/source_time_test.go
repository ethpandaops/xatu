package sentry

import (
	"sync"
	"testing"
	"time"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/google/uuid"
)

func TestSourceTimeSnapshot(t *testing.T) {
	s := &Sentry{Config: &Config{SourceHostID: "collector-host"}, id: uuid.New()}
	raw := time.Unix(1700000000, 123456789).UTC()

	for _, delta := range []time.Duration{-1234567, 0, 1234567} {
		s.clockDrift.Store(int64(delta))
		corrected := raw.Add(s.currentClockDrift())
		source := s.sourceTime(raw)
		s.clockDrift.Store(9999)

		if source.GetOriginalDateTime().AsTime() != raw || corrected.Sub(source.GetOriginalDateTime().AsTime()) != delta {
			t.Fatal("snapshot changed with correction")
		}

		if source.GetHostId() != "collector-host" || source.GetProcessId() != s.id.String() || source.GetBasis() != xatu.SourceTime_SYSTEM_WALL || source.GetPrecisionNs().GetValue() != 1 {
			t.Fatalf("wrong source identity: %v", source)
		}
	}
}

func TestSourceClockConcurrentSampling(t *testing.T) {
	s := &Sentry{Config: &Config{}, id: uuid.New()}

	var wg sync.WaitGroup
	for i := 0; i < 4; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()

			for j := 0; j < 1000; j++ {
				s.clockDrift.Store(int64(j))
				_ = s.currentClockDrift()
				_ = s.sourceTime(time.Now())
			}
		}()
	}

	wg.Wait()
}
