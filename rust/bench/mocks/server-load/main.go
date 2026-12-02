// Command server-load load-tests xatu server EventIngester/CreateEvents.
package main

import (
	"bytes"
	"compress/gzip"
	"context"
	"encoding/base64"
	"encoding/json"
	"flag"
	"fmt"
	"hash/maphash"
	"io"
	"log"
	"math/rand"
	"net/http"
	"os"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/google/uuid"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/encoding"
	"google.golang.org/grpc/metadata"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	v1 "github.com/ethpandaops/xatu/pkg/proto/eth/v1"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

type cachingGzip struct {
	seed  maphash.Seed
	mu    sync.RWMutex
	cache map[uint64][]byte
}

type cachingWriter struct {
	c   *cachingGzip
	w   io.Writer
	buf bytes.Buffer
}

func (w *cachingWriter) Write(p []byte) (int, error) { return w.buf.Write(p) }

func (w *cachingWriter) Close() error {
	key := maphash.Bytes(w.c.seed, w.buf.Bytes())

	w.c.mu.RLock()
	out, ok := w.c.cache[key]
	w.c.mu.RUnlock()

	if !ok {
		var b bytes.Buffer

		zw := gzip.NewWriter(&b)
		if _, err := zw.Write(w.buf.Bytes()); err != nil {
			return err
		}

		if err := zw.Close(); err != nil {
			return err
		}

		out = b.Bytes()

		w.c.mu.Lock()
		w.c.cache[key] = out
		w.c.mu.Unlock()
	}

	_, err := w.w.Write(out)

	return err
}

func (c *cachingGzip) Compress(w io.Writer) (io.WriteCloser, error) {
	return &cachingWriter{c: c, w: w}, nil
}

func (c *cachingGzip) Decompress(r io.Reader) (io.Reader, error) { return gzip.NewReader(r) }

func (c *cachingGzip) Name() string { return "gzip" }

type preEncoded struct{ b []byte }

type rawCodec struct{}

func (rawCodec) Marshal(v any) ([]byte, error) {
	if p, ok := v.(*preEncoded); ok {
		return p.b, nil
	}

	return proto.Marshal(v.(proto.Message))
}

func (rawCodec) Unmarshal(data []byte, v any) error { return proto.Unmarshal(data, v.(proto.Message)) }

func (rawCodec) Name() string { return "proto" }

func u64(v uint64) *wrapperspb.UInt64Value { return wrapperspb.UInt64(v) }

func root(r *rand.Rand) string {
	b := make([]byte, 32)
	r.Read(b)

	return fmt.Sprintf("0x%x", b)
}

const genesis = 1606824023

func slotTime(slot uint64) *timestamppb.Timestamp {
	return timestamppb.New(time.Unix(int64(genesis+slot*12), 0))
}

func clientMeta(r *rand.Rand, client int) *xatu.ClientMeta {
	return &xatu.ClientMeta{
		Name:           fmt.Sprintf("sentry-bench-%03d", client),
		Version:        "v1.0.0-bench",
		Id:             uuid.NewString(),
		Implementation: "Xatu",
		Os:             "linux",
		ClockDrift:     uint64(r.Intn(40)),
		ModuleName:     xatu.ModuleName_SENTRY,
		PresetName:     "mainnet",
		Labels:         map[string]string{"ethpandaops": "rocks", "region": "eu"},
		Ethereum: &xatu.ClientMeta_Ethereum{
			Network:   &xatu.ClientMeta_Ethereum_Network{Name: "mainnet", Id: 1},
			Execution: &xatu.ClientMeta_Ethereum_Execution{},
			Consensus: &xatu.ClientMeta_Ethereum_Consensus{Implementation: "lighthouse", Version: "v8.0.0"},
		},
	}
}

func slotEpoch(slot uint64) (*xatu.SlotV2, *xatu.EpochV2) {
	epoch := slot / 32

	return &xatu.SlotV2{Number: u64(slot), StartDateTime: slotTime(slot)},
		&xatu.EpochV2{Number: u64(epoch), StartDateTime: slotTime(epoch * 32)}
}

func event(r *rand.Rand, client int, slot uint64, kind int) *xatu.DecoratedEvent {
	meta := clientMeta(r, client)
	s, e := slotEpoch(slot)
	prop := &xatu.PropagationV2{SlotStartDiff: u64(uint64(r.Intn(4000)))}
	now := timestamppb.Now()
	ev := &xatu.DecoratedEvent{Meta: &xatu.Meta{Client: meta}}

	switch kind {
	case 0:
		ev.Event = &xatu.Event{Name: xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD_V2, DateTime: now, Id: uuid.NewString()}
		ev.Data = &xatu.DecoratedEvent_EthV1EventsHeadV2{EthV1EventsHeadV2: &v1.EventHeadV2{
			Slot: u64(slot), Block: root(r), PreviousDutyDependentRoot: root(r), CurrentDutyDependentRoot: root(r),
		}}
		meta.AdditionalData = &xatu.ClientMeta_EthV1EventsHeadV2{EthV1EventsHeadV2: &xatu.ClientMeta_AdditionalEthV1EventsHeadV2Data{
			Epoch: e, Slot: s, Propagation: prop,
		}}
	case 1:
		ev.Event = &xatu.Event{Name: xatu.Event_BEACON_API_ETH_V1_EVENTS_BLOCK_V2, DateTime: now, Id: uuid.NewString()}
		ev.Data = &xatu.DecoratedEvent_EthV1EventsBlockV2{EthV1EventsBlockV2: &v1.EventBlockV2{Slot: u64(slot), Block: root(r)}}
		meta.AdditionalData = &xatu.ClientMeta_EthV1EventsBlockV2{EthV1EventsBlockV2: &xatu.ClientMeta_AdditionalEthV1EventsBlockV2Data{
			Epoch: e, Slot: s, Propagation: prop,
		}}
	case 2:
		ev.Event = &xatu.Event{Name: xatu.Event_BEACON_API_ETH_V1_EVENTS_VOLUNTARY_EXIT_V2, DateTime: now, Id: uuid.NewString()}
		ev.Data = &xatu.DecoratedEvent_EthV1EventsVoluntaryExitV2{EthV1EventsVoluntaryExitV2: &v1.EventVoluntaryExitV2{
			Message:   &v1.EventVoluntaryExitMessageV2{Epoch: u64(slot / 32), ValidatorIndex: u64(uint64(r.Intn(1_000_000)))},
			Signature: root(r) + root(r)[2:] + root(r)[2:],
		}}
		meta.AdditionalData = &xatu.ClientMeta_EthV1EventsVoluntaryExitV2{EthV1EventsVoluntaryExitV2: &xatu.ClientMeta_AdditionalEthV1EventsVoluntaryExitV2Data{
			Epoch: e, WallclockEpoch: e, WallclockSlot: s,
		}}
	default:
		target := slot / 32
		ev.Event = &xatu.Event{Name: xatu.Event_BEACON_API_ETH_V1_EVENTS_ATTESTATION_V2, DateTime: now, Id: uuid.NewString()}
		ev.Data = &xatu.DecoratedEvent_EthV1EventsAttestationV2{EthV1EventsAttestationV2: &v1.AttestationV2{
			AggregationBits: "0x" + fmt.Sprintf("%0128x", r.Uint64()),
			Signature:       root(r) + root(r)[2:] + root(r)[2:],
			Data: &v1.AttestationDataV2{
				Slot: u64(slot), Index: u64(uint64(r.Intn(64))), BeaconBlockRoot: root(r),
				Source: &v1.CheckpointV2{Epoch: u64(target - 1), Root: root(r)},
				Target: &v1.CheckpointV2{Epoch: u64(target), Root: root(r)},
			},
		}}
		_, te := slotEpoch(target * 32)
		_, se := slotEpoch((target - 1) * 32)
		meta.AdditionalData = &xatu.ClientMeta_EthV1EventsAttestationV2{EthV1EventsAttestationV2: &xatu.ClientMeta_AdditionalEthV1EventsAttestationV2Data{
			Source:             &xatu.ClientMeta_AdditionalEthV1AttestationSourceV2Data{Epoch: se},
			Target:             &xatu.ClientMeta_AdditionalEthV1AttestationTargetV2Data{Epoch: te},
			Slot:               s,
			Epoch:              e,
			Propagation:        prop,
			AttestingValidator: &xatu.AttestingValidatorV2{CommitteeIndex: u64(uint64(r.Intn(64))), Index: u64(uint64(r.Intn(1_000_000)))},
		}}
	}

	return ev
}

func batch(r *rand.Rand, client, size int) *xatu.CreateEventsRequest {
	req := &xatu.CreateEventsRequest{Events: make([]*xatu.DecoratedEvent, 0, size)}
	slot := uint64(11_000_000 + r.Intn(1000))

	for i := 0; i < size; i++ {
		kind := 3

		switch x := r.Intn(100); {
		case x < 2:
			kind = 0
		case x < 4:
			kind = 1
		case x < 8:
			kind = 2
		}

		req.Events = append(req.Events, event(r, client, slot, kind))
	}

	return req
}

type result struct {
	Events        uint64             `json:"events"`
	ThroughputEPS float64            `json:"throughput_eps"`
	LatencyMS     map[string]float64 `json:"latency_ms"`
	Dropped       uint64             `json:"dropped"`
	Notes         string             `json:"notes"`
}

func postJSON(url, auth, xff string, req *xatu.CreateEventsRequest) error {
	body, err := protojson.Marshal(req)
	if err != nil {
		return err
	}

	hreq, err := http.NewRequest(http.MethodPost, url, bytes.NewReader(body))
	if err != nil {
		return err
	}

	hreq.Header.Set("Content-Type", "application/json")
	hreq.Header.Set("Authorization", auth)

	if xff != "" {
		hreq.Header.Set("X-Forwarded-For", xff)
	}

	rsp, err := http.DefaultClient.Do(hreq)
	if err != nil {
		return err
	}
	defer rsp.Body.Close()

	b, _ := io.ReadAll(rsp.Body)
	out := &xatu.CreateEventsResponse{}

	if rsp.StatusCode == http.StatusAccepted {
		if err := proto.Unmarshal(b, out); err != nil {
			return err
		}
	}

	fmt.Printf("http %d events_ingested %d %s\n", rsp.StatusCode, out.GetEventsIngested().GetValue(), strings.TrimSpace(string(b[:min(len(b), 200)])))

	return nil
}

func pct(sorted []time.Duration, p float64) float64 {
	if len(sorted) == 0 {
		return 0
	}

	idx := int(float64(len(sorted)-1) * p)

	return float64(sorted[idx].Microseconds()) / 1000
}

func main() {
	addr := flag.String("addr", "127.0.0.1:19080", "server gRPC address")
	duration := flag.Duration("duration", 30*time.Second, "measured load duration")
	warmup := flag.Duration("warmup", 3*time.Second, "unmeasured warm-up before the measured window")
	concurrency := flag.Int("concurrency", 32, "concurrent in-flight requests")
	conns := flag.Int("conns", 8, "gRPC connections")
	size := flag.Int("batch", 300, "events per request")
	payloads := flag.Int("payloads", 16, "distinct pre-built requests")
	user := flag.String("user", "bench", "basic auth user")
	pass := flag.String("pass", "bench-password", "basic auth password")
	useGzip := flag.Bool("gzip", true, "gzip-compress requests like the sentry")
	dump := flag.String("dump", "", "write one pre-built request as protobuf to this file and exit")
	once := flag.Bool("once", false, "send each pre-built request once and print the responses")
	seed := flag.Int64("seed", 1, "payload random seed")
	xff := flag.String("xff", "", "x-forwarded-for value to send")
	httpURL := flag.String("http", "", "with -once, POST protojson to this HTTP ingester URL instead of gRPC")
	brokers := flag.String("brokers", "localhost:9092", "kafka brokers for -create-topics/-delete-topics")
	createTopics := flag.String("create-topics", "", "comma separated kafka topics to create (if missing) and wait for, then exit")
	deleteTopics := flag.String("delete-topics", "", "comma separated kafka topics to delete, then exit")
	corpus := flag.String("corpus", "", "build requests from this consumoor-producer encode corpus (protobuf) instead of the attestation mix")
	rate := flag.Float64("rate", 0, "open-loop offered rate in ingested events/s; 0 drives closed-loop maximum load")
	progress := flag.Duration("progress", 0, "with -rate, print in-flight requests to stderr at this interval")
	maxInflight := flag.Int("max-inflight", 512, "with -rate, requests in flight beyond which new ones are shed and counted as dropped")
	flag.Parse()

	if *createTopics != "" || *deleteTopics != "" {
		if err := adminTopics(*brokers, *createTopics, *deleteTopics); err != nil {
			log.Fatal(err)
		}

		return
	}

	r := rand.New(rand.NewSource(*seed))

	reqs := make([]*xatu.CreateEventsRequest, *payloads)
	if *corpus != "" {
		reqs = corpusBatches(*corpus, *payloads, *size)
	} else {
		for i := range reqs {
			reqs[i] = batch(r, i, *size)
		}
	}

	if *dump != "" {
		b, err := proto.Marshal(reqs[0])
		if err != nil {
			log.Fatal(err)
		}

		if err := os.WriteFile(*dump, b, 0o600); err != nil {
			log.Fatal(err)
		}

		return
	}

	encoding.RegisterCompressor(&cachingGzip{seed: maphash.MakeSeed(), cache: map[uint64][]byte{}})

	encoded := make([]*preEncoded, len(reqs))

	for i, req := range reqs {
		b, err := proto.Marshal(req)
		if err != nil {
			log.Fatal(err)
		}

		encoded[i] = &preEncoded{b: b}
	}

	callOpts := []grpc.CallOption{grpc.MaxCallSendMsgSize(100 << 20), grpc.ForceCodec(rawCodec{})}
	if *useGzip {
		callOpts = append(callOpts, grpc.UseCompressor("gzip"))
	}

	clients := make([]*grpc.ClientConn, *conns)

	for i := range clients {
		cc, err := grpc.NewClient(*addr, grpc.WithTransportCredentials(insecure.NewCredentials()))
		if err != nil {
			log.Fatal(err)
		}

		defer cc.Close()

		clients[i] = cc
	}

	auth := "Basic " + base64.StdEncoding.EncodeToString([]byte(*user+":"+*pass))
	baseCtx := metadata.AppendToOutgoingContext(context.Background(), "authorization", auth)
	if *xff != "" {
		baseCtx = metadata.AppendToOutgoingContext(baseCtx, "x-forwarded-for", *xff)
	}

	if *once && *httpURL != "" {
		for i, req := range reqs {
			if err := postJSON(*httpURL, auth, *xff, req); err != nil {
				log.Fatalf("request %d: %v", i, err)
			}
		}

		return
	}

	if *once {
		for i, req := range reqs {
			rsp := &xatu.CreateEventsResponse{}
			err := clients[0].Invoke(baseCtx, xatu.EventIngester_CreateEvents_FullMethodName, encoded[i], rsp, callOpts...)
			if err != nil {
				log.Fatalf("request %d: %v", i, err)
			}

			fmt.Printf("request %d: sent %d events_ingested %d\n", i, len(req.Events), rsp.GetEventsIngested().GetValue())
		}

		return
	}

	if *rate > 0 {
		runRate(clients, baseCtx, encoded, callOpts, *rate, *warmup, *duration, *maxInflight, *size, *progress)

		return
	}

	var (
		measuring atomic.Bool
		stop      atomic.Bool
		accepted  atomic.Uint64
		failures  atomic.Uint64
		mu        sync.Mutex
		latencies []time.Duration
		wg        sync.WaitGroup
	)

	for w := 0; w < *concurrency; w++ {
		wg.Add(1)

		go func(w int) {
			defer wg.Done()

			local := make([]time.Duration, 0, 4096)
			client := clients[w%len(clients)]

			for i := w; !stop.Load(); i++ {
				req := encoded[i%len(encoded)]
				rsp := &xatu.CreateEventsResponse{}
				ctx, cancel := context.WithTimeout(baseCtx, 60*time.Second)
				start := time.Now()
				err := client.Invoke(ctx, xatu.EventIngester_CreateEvents_FullMethodName, req, rsp, callOpts...)
				elapsed := time.Since(start)

				cancel()

				if !measuring.Load() || stop.Load() {
					continue
				}

				if err != nil {
					failures.Add(1)

					continue
				}

				accepted.Add(rsp.GetEventsIngested().GetValue())
				local = append(local, elapsed)
			}

			mu.Lock()
			latencies = append(latencies, local...)
			mu.Unlock()
		}(w)
	}

	time.Sleep(*warmup)
	measuring.Store(true)
	start := time.Now()
	time.Sleep(*duration)
	stop.Store(true)
	elapsed := time.Since(start)
	wg.Wait()

	sort.Slice(latencies, func(i, j int) bool { return latencies[i] < latencies[j] })

	out := result{
		Events:        accepted.Load(),
		ThroughputEPS: float64(accepted.Load()) / elapsed.Seconds(),
		LatencyMS: map[string]float64{
			"p50": pct(latencies, 0.50),
			"p95": pct(latencies, 0.95),
			"p99": pct(latencies, 0.99),
		},
		Dropped: failures.Load() * uint64(*size),
		Notes: fmt.Sprintf(
			"gRPC CreateEvents, %d in-flight over %d conns, %d events/request (gzip=%t), basic auth + user eventFilter (~4%% dropped); "+
				"events = sum of events_ingested; latency = client RPC round trip incl. sync Kafka delivery; %d requests ok, %d failed",
			*concurrency, *conns, *size, *useGzip, len(latencies), failures.Load(),
		),
	}

	enc := json.NewEncoder(os.Stdout)
	if err := enc.Encode(out); err != nil {
		log.Fatal(err)
	}
}
