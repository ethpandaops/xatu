package main

import (
	"context"
	"encoding/json"
	"fmt"
	"log"
	"os"
	"sort"
	"sync"
	"sync/atomic"
	"time"

	"google.golang.org/grpc"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const stragglerWait = 30 * time.Second

func runRate(clients []*grpc.ClientConn, ctx context.Context, encoded []*preEncoded, opts []grpc.CallOption,
	rate float64, warmup, duration time.Duration, maxInflight, size int, progress time.Duration) {
	ingested := make([]uint64, len(encoded))

	for i, req := range encoded {
		rsp := &xatu.CreateEventsResponse{}
		if err := clients[0].Invoke(ctx, xatu.EventIngester_CreateEvents_FullMethodName, req, rsp, opts...); err != nil {
			log.Fatalf("calibration request %d: %v", i, err)
		}

		ingested[i] = rsp.GetEventsIngested().GetValue()
	}

	var (
		inflight, pending                          atomic.Int64
		okEvents, failedReqs, failedEvents         atomic.Uint64
		shedReqs, shedEvents, pendingEvents, total atomic.Uint64
		mu                                         sync.Mutex
		latencies                                  []time.Duration
		wg                                         sync.WaitGroup
	)

	start := time.Now()

	if progress > 0 {
		go func() {
			for range time.Tick(progress) {
				fmt.Fprintf(os.Stderr, "%s inflight=%d shed=%d\n", time.Now().Format("15:04:05.000"), inflight.Load(), shedReqs.Load())
			}
		}()
	}

	measureFrom := start.Add(warmup)
	measureTo := measureFrom.Add(duration)
	next := start

	for i := 0; next.Before(measureTo); i++ {
		if d := time.Until(next); d > 0 {
			time.Sleep(d)
		}

		idx := i % len(encoded)
		n := ingested[idx]
		intended := next
		inWindow := !intended.Before(measureFrom)
		next = next.Add(time.Duration(float64(n) / rate * float64(time.Second)))

		if inWindow {
			total.Add(1)
		}

		if inflight.Load() >= int64(maxInflight) {
			if inWindow {
				shedReqs.Add(1)
				shedEvents.Add(n)
			}

			continue
		}

		inflight.Add(1)

		if inWindow {
			pending.Add(1)
			pendingEvents.Add(n)
		}

		wg.Add(1)

		go func(client *grpc.ClientConn) {
			defer wg.Done()
			defer inflight.Add(-1)

			rsp := &xatu.CreateEventsResponse{}
			rctx, cancel := context.WithTimeout(ctx, 60*time.Second)
			err := client.Invoke(rctx, xatu.EventIngester_CreateEvents_FullMethodName, encoded[idx], rsp, opts...)
			done := time.Now()

			cancel()

			if err == nil && !done.Before(measureFrom) && done.Before(measureTo) {
				okEvents.Add(rsp.GetEventsIngested().GetValue())
			}

			if !inWindow {
				return
			}

			pending.Add(-1)
			pendingEvents.Add(^(n - 1))

			if err != nil {
				failedReqs.Add(1)
				failedEvents.Add(n)

				return
			}

			mu.Lock()
			latencies = append(latencies, done.Sub(intended))
			mu.Unlock()
		}(clients[i%len(clients)])
	}

	finished := make(chan struct{})

	go func() {
		wg.Wait()
		close(finished)
	}()

	select {
	case <-finished:
	case <-time.After(stragglerWait):
	}

	mu.Lock()
	sorted := append([]time.Duration(nil), latencies...)
	mu.Unlock()

	incompleteReqs, incompleteEvents := pending.Load(), pendingEvents.Load()

	for j := int64(0); j < incompleteReqs; j++ {
		sorted = append(sorted, duration+stragglerWait)
	}

	sort.Slice(sorted, func(i, j int) bool { return sorted[i] < sorted[j] })

	out := result{
		Events:        okEvents.Load(),
		ThroughputEPS: float64(okEvents.Load()) / duration.Seconds(),
		LatencyMS: map[string]float64{
			"p50": pct(sorted, 0.50),
			"p95": pct(sorted, 0.95),
			"p99": pct(sorted, 0.99),
		},
		Dropped: failedEvents.Load() + shedEvents.Load() + incompleteEvents,
		Notes: fmt.Sprintf(
			"open loop at %.0f ingested events/s, %d events/request (gzip), %d conns; "+
				"events = ingested events of RPCs completing in the window; latency = completion minus scheduled send time; "+
				"%d requests scheduled, %d failed, %d shed at %d in flight, %d unfinished %s after the window",
			rate, size, len(clients), total.Load(), failedReqs.Load(), shedReqs.Load(), maxInflight, incompleteReqs, stragglerWait,
		),
	}

	if err := json.NewEncoder(os.Stdout).Encode(out); err != nil {
		log.Fatal(err)
	}
}
