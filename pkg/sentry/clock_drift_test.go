package sentry

import (
	"context"
	"io"
	"sync"
	"testing"
	"time"

	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/require"

	"github.com/ethpandaops/xatu/pkg/sentry/ethereum"
)

func newClockDriftTestSentry(t *testing.T) *Sentry {
	t.Helper()

	logger := logrus.New()
	logger.SetOutput(io.Discard)
	node, err := ethereum.NewBeaconNode(context.Background(), "clock-test", &ethereum.Config{
		BeaconNodeAddress: "http://127.0.0.1:1",
	}, logger, &ethereum.Options{})
	require.NoError(t, err)
	// The node is not started: these tests only use its initial local metadata.
	return &Sentry{Config: &Config{Name: "clock-test"}, beacon: node}
}

func TestClientMetaUsesAppliedClockDriftSnapshot(t *testing.T) {
	s := newClockDriftTestSentry(t)
	raw := time.Unix(1700000000, 456789123)

	for _, drift := range []time.Duration{-32 * time.Millisecond, 0, 32 * time.Millisecond} {
		t.Run(drift.String(), func(t *testing.T) {
			s.clockDrift.Store(int64(drift))
			snapshot := time.Duration(s.clockDrift.Load())
			corrected := raw.Add(snapshot)
			// NTP may refresh between capturing the timestamp and constructing metadata.
			s.clockDrift.Store(int64(77 * time.Millisecond))
			meta, err := s.createNewClientMeta(context.Background(), snapshot)
			require.NoError(t, err)
			require.NotNil(t, meta.GetClockDriftMs())
			require.Equal(t, snapshot.Milliseconds(), meta.GetClockDriftMs().GetValue())
			require.Equal(t, uint64(snapshot.Milliseconds()), meta.GetClockDrift())
			require.Equal(t, raw, corrected.Add(-time.Duration(meta.GetClockDriftMs().GetValue())*time.Millisecond))
		})
	}
	// Uncorrected sources such as OTLP pass zero even if Sentry has a nonzero offset.
	meta, err := s.createNewClientMeta(context.Background(), 0)
	require.NoError(t, err)
	require.Zero(t, meta.GetClockDriftMs().GetValue())
	require.Zero(t, meta.GetClockDrift())
}

func TestConcurrentClockDriftSnapshots(t *testing.T) {
	s := newClockDriftTestSentry(t)

	var workers sync.WaitGroup

	start := make(chan struct{})

	workers.Add(1)
	go func() {
		defer workers.Done()

		<-start

		for i := 0; i < 10000; i++ {
			s.clockDrift.Store(int64(time.Duration(i%65-32) * time.Millisecond))
		}
	}()

	for i := 0; i < 4; i++ {
		workers.Add(1)
		go func() {
			defer workers.Done()

			<-start

			for j := 0; j < 1000; j++ {
				snapshot := time.Duration(s.clockDrift.Load())

				meta, err := s.createNewClientMeta(context.Background(), snapshot)
				if err != nil {
					t.Error(err)

					return
				}

				if meta.GetClockDriftMs() == nil || meta.GetClockDriftMs().GetValue() != snapshot.Milliseconds() || meta.GetClockDrift() != uint64(snapshot.Milliseconds()) {
					t.Error("clock metadata did not retain the applied snapshot")

					return
				}
			}
		}()
	}

	close(start)
	workers.Wait()
}
