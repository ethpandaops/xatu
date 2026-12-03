package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"net/http"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	_ "google.golang.org/grpc/encoding/gzip"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	v1 "github.com/ethpandaops/xatu/pkg/proto/eth/v1"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func headEvent(prefix string, n uint64) *xatu.DecoratedEvent {
	slot := 11_000_000 + n%100_000
	epoch := slot / 32
	ts := func(s uint64) *timestamppb.Timestamp { return timestamppb.New(time.Unix(int64(1606824023+s*12), 0)) }

	return &xatu.DecoratedEvent{
		Event: &xatu.Event{Name: xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD_V2, DateTime: timestamppb.Now(), Id: fmt.Sprintf("%s-%d", prefix, n)},
		Meta: &xatu.Meta{Client: &xatu.ClientMeta{
			Name:           prefix,
			Version:        "v1.0.0-fault",
			Id:             "00000000-0000-0000-0000-000000000001",
			Implementation: "Xatu",
			ModuleName:     xatu.ModuleName_SENTRY,
			Ethereum: &xatu.ClientMeta_Ethereum{
				Network:   &xatu.ClientMeta_Ethereum_Network{Name: "mainnet", Id: 1},
				Execution: &xatu.ClientMeta_Ethereum_Execution{},
				Consensus: &xatu.ClientMeta_Ethereum_Consensus{Implementation: "lighthouse", Version: "v8.0.0"},
			},
			AdditionalData: &xatu.ClientMeta_EthV1EventsHeadV2{EthV1EventsHeadV2: &xatu.ClientMeta_AdditionalEthV1EventsHeadV2Data{
				Epoch:       &xatu.EpochV2{Number: wrapperspb.UInt64(epoch), StartDateTime: ts(epoch * 32)},
				Slot:        &xatu.SlotV2{Number: wrapperspb.UInt64(slot), StartDateTime: ts(slot)},
				Propagation: &xatu.PropagationV2{SlotStartDiff: wrapperspb.UInt64(1200)},
			},
			},
		}},
		Data: &xatu.DecoratedEvent_EthV1EventsHeadV2{EthV1EventsHeadV2: &v1.EventHeadV2{
			Slot:                      wrapperspb.UInt64(slot),
			Block:                     "0x" + fmt.Sprintf("%064x", n),
			PreviousDutyDependentRoot: "0x" + fmt.Sprintf("%064x", slot+1),
			CurrentDutyDependentRoot:  "0x" + fmt.Sprintf("%064x", slot+2),
		}},
	}
}

type loadResult struct {
	Requests     uint64            `json:"requests"`
	Offered      uint64            `json:"offered"`
	Acked        uint64            `json:"acked"`
	Failed       uint64            `json:"failed"`
	Skipped      uint64            `json:"skipped_slots"`
	Retries      uint64            `json:"retries"`
	Errors       map[string]uint64 `json:"errors"`
	ElapsedS     float64           `json:"elapsed_s"`
	MaxLatencyMS float64           `json:"max_latency_ms"`
}

func runLoad(args []string) error {
	fs := flag.NewFlagSet("load", flag.ExitOnError)
	grpcAddr := fs.String("grpc", "", "server gRPC address")
	httpURL := fs.String("http", "", "server HTTP ingester URL (instead of -grpc)")
	rate := fs.Float64("rate", 2000, "offered events per second")
	batchSize := fs.Int("batch", 50, "events per request")
	workers := fs.Int("workers", 16, "maximum requests in flight")
	duration := fs.Duration("duration", 30*time.Second, "how long to offer load")
	timeout := fs.Duration("timeout", 30*time.Second, "per-request deadline")
	prefix := fs.String("prefix", "run", "event id prefix")
	logPath := fs.String("log", "requests.log", "per-request log: first_seq count status start_ms end_ms")
	user := fs.String("user", "", "basic auth user")
	pass := fs.String("pass", "", "basic auth password")
	stopFile := fs.String("stop-file", "", "stop offering load once this file exists")
	attempts := fs.Int("attempts", 1, "attempts per request, retried like the xatu output: on Unavailable, Internal, ResourceExhausted, Unknown and Canceled (HTTP: 5xx and transport errors) with 0.5s exponential backoff, all within -timeout")

	if err := fs.Parse(args); err != nil {
		return err
	}

	logFile, err := os.Create(*logPath)
	if err != nil {
		return err
	}
	defer logFile.Close()

	logW := bufio.NewWriter(logFile)
	defer logW.Flush()

	var logMu sync.Mutex

	ctx := context.Background()
	if *user != "" {
		auth := "Basic " + base64.StdEncoding.EncodeToString([]byte(*user+":"+*pass))
		ctx = metadata.AppendToOutgoingContext(ctx, "authorization", auth)
	}

	var send func(ctx context.Context, req *xatu.CreateEventsRequest) (string, error)

	if *httpURL != "" {
		client := &http.Client{}
		authHeader := ""

		if *user != "" {
			authHeader = "Basic " + base64.StdEncoding.EncodeToString([]byte(*user+":"+*pass))
		}

		send = func(ctx context.Context, req *xatu.CreateEventsRequest) (string, error) {
			body, err := proto.Marshal(req)
			if err != nil {
				return "marshal", err
			}

			hreq, err := http.NewRequestWithContext(ctx, http.MethodPost, *httpURL, bytes.NewReader(body))
			if err != nil {
				return "request", err
			}

			hreq.Header.Set("Content-Type", "application/x-protobuf")

			if authHeader != "" {
				hreq.Header.Set("Authorization", authHeader)
			}

			rsp, err := client.Do(hreq)
			if err != nil {
				if ctx.Err() != nil {
					return "timeout", err
				}

				return "transport", err
			}
			defer rsp.Body.Close()

			b, _ := io.ReadAll(rsp.Body)

			if rsp.StatusCode != http.StatusAccepted {
				return fmt.Sprintf("http_%d", rsp.StatusCode), fmt.Errorf("status %d: %s", rsp.StatusCode, bytes.TrimSpace(b))
			}

			return "ok", nil
		}
	} else {
		conn, err := grpc.NewClient(*grpcAddr,
			grpc.WithTransportCredentials(insecure.NewCredentials()),
			grpc.WithDefaultCallOptions(grpc.UseCompressor("gzip"), grpc.MaxCallSendMsgSize(100<<20)))
		if err != nil {
			return err
		}
		defer conn.Close()

		client := xatu.NewEventIngesterClient(conn)
		send = func(ctx context.Context, req *xatu.CreateEventsRequest) (string, error) {
			rsp, err := client.CreateEvents(ctx, req)
			if err != nil {
				return status.Code(err).String(), err
			}

			if got := rsp.GetEventsIngested().GetValue(); got != uint64(len(req.GetEvents())) {
				return "short_ack", fmt.Errorf("events_ingested %d of %d", got, len(req.GetEvents()))
			}

			return "ok", nil
		}
	}

	var (
		seq       atomic.Uint64
		requests  atomic.Uint64
		offered   atomic.Uint64
		acked     atomic.Uint64
		failed    atomic.Uint64
		skipped   atomic.Uint64
		retried   atomic.Uint64
		maxLatNS  atomic.Int64
		errMu     sync.Mutex
		errCounts = map[string]uint64{}
		lastErr   = map[string]string{}
	)

	slots := make(chan struct{}, *workers)

	var wg sync.WaitGroup

	for w := 0; w < *workers; w++ {
		wg.Add(1)

		go func() {
			defer wg.Done()

			for range slots {
				first := seq.Add(uint64(*batchSize)) - uint64(*batchSize)
				req := &xatu.CreateEventsRequest{Events: make([]*xatu.DecoratedEvent, 0, *batchSize)}

				for i := 0; i < *batchSize; i++ {
					n := first + uint64(i)
					req.Events = append(req.Events, headEvent(*prefix, n))
				}

				rctx, cancel := context.WithTimeout(ctx, *timeout)
				start := time.Now()

				var (
					code string
					err  error
				)

				for attempt := 1; ; attempt++ {
					code, err = send(rctx, req)
					if err == nil || attempt >= *attempts || !retryable(code) {
						break
					}

					retried.Add(1)

					select {
					case <-rctx.Done():
					case <-time.After(500 * time.Millisecond * time.Duration(1<<(attempt-1))):
					}

					if rctx.Err() != nil {
						break
					}
				}

				lat := time.Since(start).Nanoseconds()

				cancel()

				for {
					cur := maxLatNS.Load()
					if lat <= cur || maxLatNS.CompareAndSwap(cur, lat) {
						break
					}
				}

				requests.Add(1)
				offered.Add(uint64(*batchSize))

				if err == nil {
					acked.Add(uint64(*batchSize))
				} else {
					failed.Add(uint64(*batchSize))
					errMu.Lock()
					errCounts[code]++
					lastErr[code] = err.Error()
					errMu.Unlock()
				}

				logMu.Lock()
				fmt.Fprintf(logW, "%d %d %s %d %d\n", first, *batchSize, code, start.UnixMilli(), time.Now().UnixMilli())
				logMu.Unlock()
			}
		}()
	}

	interval := time.Duration(float64(time.Second) * float64(*batchSize) / *rate)
	start := time.Now()
	deadline := start.Add(*duration)
	next := start

	for time.Now().Before(deadline) {
		if *stopFile != "" {
			if _, err := os.Stat(*stopFile); err == nil {
				break
			}
		}

		select {
		case slots <- struct{}{}:
		default:
			skipped.Add(1)
		}

		next = next.Add(interval)
		if d := time.Until(next); d > 0 {
			time.Sleep(d)
		}
	}

	close(slots)
	wg.Wait()

	for code, msg := range lastErr {
		fmt.Fprintf(os.Stderr, "last %s error: %s\n", code, msg)
	}

	return json.NewEncoder(os.Stdout).Encode(loadResult{
		Requests:     requests.Load(),
		Offered:      offered.Load(),
		Acked:        acked.Load(),
		Failed:       failed.Load(),
		Skipped:      skipped.Load(),
		Retries:      retried.Load(),
		Errors:       errCounts,
		ElapsedS:     time.Since(start).Seconds(),
		MaxLatencyMS: float64(maxLatNS.Load()) / 1e6,
	})
}

func retryable(code string) bool {
	switch code {
	case "Unavailable", "Internal", "ResourceExhausted", "Unknown", "Canceled", "transport":
		return true
	}

	return strings.HasPrefix(code, "http_5")
}
