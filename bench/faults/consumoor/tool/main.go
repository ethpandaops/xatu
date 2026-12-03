// Command consumoor-faults produces numbered events for the consumoor fault scenarios and reads back Kafka state.
package main

import (
	"bufio"
	"context"
	"encoding/base64"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/twmb/franz-go/pkg/kadm"
	"github.com/twmb/franz-go/pkg/kgo"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	v1 "github.com/ethpandaops/xatu/pkg/proto/eth/v1"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// RejectedSlotBase marks events a ClickHouse table can be made to reject: their slot is RejectedSlotBase + id.
const RejectedSlotBase = 4_000_000_000

func headEvent(id int64, slot *wrapperspb.UInt64Value, name xatu.Event_Name) *xatu.DecoratedEvent {
	return &xatu.DecoratedEvent{
		Event: &xatu.Event{
			Name:     name,
			DateTime: timestamppb.Now(),
			Id:       fmt.Sprintf("00000000-0000-4000-8000-%012d", id),
		},
		Meta: &xatu.Meta{
			Client: &xatu.ClientMeta{
				Name:           "faults",
				Version:        "v0.0.0",
				Implementation: "Xatu",
				Ethereum: &xatu.ClientMeta_Ethereum{
					Network:   &xatu.ClientMeta_Ethereum_Network{Name: "faults", Id: 1},
					Consensus: &xatu.ClientMeta_Ethereum_Consensus{Implementation: "lighthouse", Version: "v1"},
				},
			},
		},
		Data: &xatu.DecoratedEvent_EthV1EventsHeadV2{EthV1EventsHeadV2: &v1.EventHeadV2{
			Slot:  slot,
			Block: fmt.Sprintf("0x%064x", id),
		}},
	}
}

func payload(id int64, poisonEvery int64, poison string) ([]byte, string) {
	kind := "valid"
	if poisonEvery > 0 && id%poisonEvery == poisonEvery-1 {
		kind = poison
	}

	var ev *xatu.DecoratedEvent

	switch kind {
	case "garbage":
		return []byte(fmt.Sprintf("{not json %d", id)), kind
	case "invalid":
		ev = headEvent(id, nil, xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD_V2)
	case "unrouted":
		ev = headEvent(id, wrapperspb.UInt64(uint64(id)), xatu.Event_BEACON_API_ETH_V1_EVENTS_UNKNOWN)
	case "rejected":
		ev = headEvent(id, wrapperspb.UInt64(uint64(RejectedSlotBase+id)), xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD_V2)
	default:
		ev = headEvent(id, wrapperspb.UInt64(uint64(id)), xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD_V2)
	}

	b, err := protojson.Marshal(ev)
	if err != nil {
		panic(err)
	}

	return b, kind
}

func ensureTopic(ctx context.Context, adm *kadm.Client, topic string, partitions int32) {
	td, err := adm.ListTopics(ctx, topic)
	if err == nil && td.Has(topic) {
		return
	}

	if _, err := adm.CreateTopic(ctx, partitions, 1, nil, topic); err != nil && !strings.Contains(err.Error(), "TOPIC_ALREADY_EXISTS") {
		panic(err)
	}

	for range 100 {
		td, err := adm.ListTopics(ctx, topic)
		if err == nil && td.Has(topic) && len(td[topic].Partitions) == int(partitions) {
			return
		}

		time.Sleep(100 * time.Millisecond)
	}
}

func runProduce(cl *kgo.Client, adm *kadm.Client, topic string, partitions int32, start, count int64, rate float64, poisonEvery int64, poison, mapPath string) {
	ctx := context.Background()
	ensureTopic(ctx, adm, topic, partitions)

	mf, err := os.OpenFile(mapPath, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
	if err != nil {
		panic(err)
	}
	defer mf.Close()

	w := bufio.NewWriter(mf)

	var (
		mu       sync.Mutex
		produced atomic.Int64
		failed   atomic.Int64
		kinds    = map[string]int64{}
	)

	begin := time.Now()

	for i := range count {
		id := start + i
		if rate > 0 {
			due := begin.Add(time.Duration(float64(i) / rate * float64(time.Second)))
			if d := time.Until(due); d > 0 {
				time.Sleep(d)
			}
		}

		value, kind := payload(id, poisonEvery, poison)
		rec := &kgo.Record{Topic: topic, Partition: int32(id % int64(partitions)), Value: value}

		cl.Produce(ctx, rec, func(r *kgo.Record, err error) {
			mu.Lock()
			defer mu.Unlock()

			if err != nil {
				failed.Add(1)
				fmt.Fprintf(w, "%d\t-1\t-1\t%s\n", id, kind)

				return
			}

			produced.Add(1)
			kinds[kind]++
			fmt.Fprintf(w, "%d\t%d\t%d\t%s\n", id, r.Partition, r.Offset, kind)
		})
	}

	if err := cl.Flush(ctx); err != nil {
		panic(err)
	}

	mu.Lock()
	defer mu.Unlock()

	if err := w.Flush(); err != nil {
		panic(err)
	}

	out, _ := json.Marshal(map[string]any{
		"produced": produced.Load(),
		"failed":   failed.Load(),
		"kinds":    kinds,
		"seconds":  time.Since(begin).Seconds(),
	})
	fmt.Println(string(out))
}

func runOffsets(adm *kadm.Client, topic, group string) {
	ctx := context.Background()
	committed := map[int32]int64{}

	if resp, err := adm.FetchOffsets(ctx, group); err == nil {
		resp.Each(func(o kadm.OffsetResponse) {
			if o.Topic == topic && o.Err == nil {
				committed[o.Partition] = o.At
			}
		})
	}

	end := map[int32]int64{}

	ends, err := adm.ListEndOffsets(ctx, topic)
	if err != nil {
		panic(err)
	}

	ends.Each(func(o kadm.ListedOffset) {
		end[o.Partition] = o.Offset
	})

	out, _ := json.Marshal(map[string]any{"committed": committed, "end": end})
	fmt.Println(string(out))
}

func runDLQ(cl *kgo.Client, adm *kadm.Client, topic, outPath string) {
	ctx := context.Background()

	ends, err := adm.ListEndOffsets(ctx, topic)
	if err != nil || ends.Error() != nil {
		fmt.Println(`{"total":0,"by_reason":{}}`)

		return
	}

	remaining := int64(0)
	starts, _ := adm.ListStartOffsets(ctx, topic)
	ends.Each(func(o kadm.ListedOffset) {
		s, _ := starts.Lookup(topic, o.Partition)
		remaining += o.Offset - s.Offset
	})

	cl.AddConsumeTopics(topic)

	f, err := os.Create(outPath)
	if err != nil {
		panic(err)
	}
	defer f.Close()

	w := bufio.NewWriter(f)
	byReason := map[string]int64{}
	total := int64(0)
	deadline := time.Now().Add(30 * time.Second)

	for total < remaining && time.Now().Before(deadline) {
		fctx, cancel := context.WithTimeout(ctx, 2*time.Second)
		fetches := cl.PollFetches(fctx)
		cancel()
		fetches.EachRecord(func(r *kgo.Record) {
			total++

			var env struct {
				Reason    string `json:"reason"`
				Topic     string `json:"source_topic"`
				Partition int32  `json:"source_partition"`
				Offset    int64  `json:"source_offset"`
				Payload   string `json:"payload_base64"`
			}

			if json.Unmarshal(r.Value, &env) != nil {
				byReason["unparseable"]++

				return
			}

			byReason[env.Reason]++
			raw, _ := base64.StdEncoding.DecodeString(env.Payload)
			fmt.Fprintf(w, "%s\t%s\t%d\t%d\t%d\n", env.Reason, env.Topic, env.Partition, env.Offset, len(raw))
		})
	}

	if err := w.Flush(); err != nil {
		panic(err)
	}

	out, _ := json.Marshal(map[string]any{"total": total, "by_reason": byReason})
	fmt.Println(string(out))
}

func main() {
	brokers := flag.String("brokers", "localhost:9092", "kafka brokers")
	mode := flag.String("mode", "produce", "produce, offsets, dlq or delete (topics and the group)")
	topic := flag.String("topic", "faults-consumoor", "topic")
	group := flag.String("group", "", "consumer group (offsets, delete)")
	partitions := flag.Int("partitions", 4, "partitions when produce creates the topic")
	start := flag.Int64("start", 0, "first event id")
	count := flag.Int64("count", 10000, "events to produce")
	rate := flag.Float64("rate", 0, "events per second, 0 for as fast as possible")
	poisonEvery := flag.Int64("poison-every", 0, "every n-th event is a poison message")
	poison := flag.String("poison", "garbage", "poison kind: garbage (not JSON), invalid (head event without slot), unrouted (event name without a route) or rejected (slot >= 4e9)")
	mapPath := flag.String("map", "produced.tsv", "produce appends id, partition, offset, kind per record; dlq writes reason, topic, partition, offset, payload size")
	flag.Parse()

	cl, err := kgo.NewClient(
		kgo.SeedBrokers(strings.Split(*brokers, ",")...),
		kgo.ProducerLinger(5*time.Millisecond),
		kgo.RecordPartitioner(kgo.ManualPartitioner()),
		kgo.RecordRetries(1<<30),
		kgo.ConsumeResetOffset(kgo.NewOffset().AtStart()),
	)
	if err != nil {
		panic(err)
	}
	defer cl.Close()

	adm := kadm.NewClient(cl)

	switch *mode {
	case "produce":
		runProduce(cl, adm, *topic, int32(*partitions), *start, *count, *rate, *poisonEvery, *poison, *mapPath)
	case "offsets":
		runOffsets(adm, *topic, *group)
	case "dlq":
		runDLQ(cl, adm, *topic, *mapPath)
	case "delete":
		ctx := context.Background()
		if *group != "" {
			_, _ = adm.DeleteGroups(ctx, strings.Split(*group, ",")...)
		}
		_, _ = adm.DeleteTopics(ctx, strings.Split(*topic, ",")...)
	default:
		panic("unknown mode " + *mode)
	}
}
