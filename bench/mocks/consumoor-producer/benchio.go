package main

import (
	"bufio"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"math/rand"
	"os"
	"sort"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/twmb/franz-go/pkg/kadm"
	"github.com/twmb/franz-go/pkg/kerr"
	"github.com/twmb/franz-go/pkg/kgo"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func benchPlan(templates []*template, count int, seed int64, uniform, allNames bool) []*template {
	byName := map[xatu.Event_Name]*template{}
	for _, t := range templates {
		if _, ok := benchWeights[t.name]; (ok || allNames) && byName[t.name] == nil {
			byName[t.name] = t
		}
	}

	names := make([]xatu.Event_Name, 0, len(byName))
	for n := range byName {
		names = append(names, n)
	}
	sort.Slice(names, func(i, j int) bool { return names[i] < names[j] })

	var wheel []*template
	for _, n := range names {
		weight := benchWeights[n]
		if uniform || allNames {
			weight = 1
		}
		for i := 0; i < weight; i++ {
			wheel = append(wheel, byName[n])
		}
	}

	rng := rand.New(rand.NewSource(seed))
	plan := make([]*template, count)
	for i := range plan {
		plan[i] = wheel[rng.Intn(len(wheel))]
	}

	return plan
}

func runReset(cl *kgo.Client, prefix, groupPrefix string, partitions int32, keepTopics bool, names []xatu.Event_Name) {
	ctx := context.Background()
	adm := kadm.NewClient(cl)

	topics, err := adm.ListTopics(ctx)
	if err != nil {
		panic(err)
	}

	var stale, kept []string
	for _, t := range topics.Names() {
		if !strings.HasPrefix(t, prefix) {
			continue
		}
		if keepTopics {
			kept = append(kept, t)
		} else {
			stale = append(stale, t)
		}
	}
	setSegmentBytes(ctx, adm, kept)
	if len(stale) > 0 {
		if _, err := adm.DeleteTopics(ctx, stale...); err != nil {
			panic(err)
		}
	}

	groups, err := adm.ListGroups(ctx)
	if err != nil {
		panic(err)
	}

	var oldGroups []string
	for _, g := range groups.Groups() {
		if strings.HasPrefix(g, groupPrefix) {
			oldGroups = append(oldGroups, g)
		}
	}
	deleteGroups(ctx, adm, oldGroups)

	if partitions <= 0 || keepTopics {
		fmt.Printf("{\"deleted_topics\":%d,\"deleted_groups\":%d,\"created_topics\":0}\n", len(stale), len(oldGroups))

		return
	}

	if len(names) == 0 {
		for n := range benchWeights {
			names = append(names, n)
		}
	}
	want := make([]string, 0, len(names))
	for _, n := range names {
		want = append(want, topicFor(prefix, n, false))
	}
	sort.Strings(want)

	deadline := time.Now().Add(60 * time.Second)
	for {
		segmentBytes := benchSegmentBytes
		resp, err := adm.CreateTopics(ctx, partitions, 1, map[string]*string{"segment.bytes": &segmentBytes}, want...)
		if err != nil {
			panic(err)
		}

		pending := 0
		for _, r := range resp.Sorted() {
			if r.Err != nil {
				pending++
			}
		}
		if pending == 0 {
			break
		}
		if time.Now().After(deadline) {
			panic(fmt.Sprintf("%d bench topics could not be recreated", pending))
		}
		time.Sleep(time.Second)
	}

	fmt.Printf("{\"deleted_topics\":%d,\"deleted_groups\":%d,\"created_topics\":%d}\n", len(stale), len(oldGroups), len(want))
}

func deleteGroups(ctx context.Context, adm *kadm.Client, groups []string) {
	deadline := time.Now().Add(90 * time.Second)
	for len(groups) > 0 {
		resp, err := adm.DeleteGroups(ctx, groups...)
		if err != nil {
			panic(err)
		}

		var remaining []string
		for _, r := range resp.Sorted() {
			if r.Err != nil && !errors.Is(r.Err, kerr.GroupIDNotFound) {
				remaining = append(remaining, r.Group)
			}
		}
		if len(remaining) > 0 && time.Now().After(deadline) {
			panic(fmt.Sprintf("consumer groups still not deletable: %v", remaining))
		}
		groups = remaining
		if len(groups) > 0 {
			time.Sleep(2 * time.Second)
		}
	}
}

func runEncode(templates []*template, prefix, out string, count, workers int, seed int64, uniform, allNames bool, marshal func(*xatu.DecoratedEvent) []byte) {
	plan := benchPlan(templates, count, seed, uniform, allNames)

	f, err := os.Create(out)
	if err != nil {
		panic(err)
	}
	defer f.Close()

	w := bufio.NewWriterSize(f, 4<<20)
	defer w.Flush()

	type rec struct {
		topic string
		value []byte
	}

	ch := make(chan rec, 4096)
	var wg sync.WaitGroup
	chunk := (len(plan) + workers - 1) / workers
	for i := 0; i < workers; i++ {
		lo, hi := i*chunk, min((i+1)*chunk, len(plan))
		if lo >= hi {
			continue
		}
		wg.Add(1)
		go func(i, lo, hi int) {
			defer wg.Done()
			fl := &filler{rng: rand.New(rand.NewSource(seed + int64(i) + 1)), base: time.Now()}
			for _, t := range plan[lo:hi] {
				ch <- rec{topic: topicFor(prefix, t.name, false), value: marshal(fl.event(t))}
			}
		}(i, lo, hi)
	}
	go func() {
		wg.Wait()
		close(ch)
	}()

	var n, bytes int64
	var hdr [binary.MaxVarintLen64]byte
	for r := range ch {
		k := binary.PutUvarint(hdr[:], uint64(len(r.topic)))
		w.Write(hdr[:k])
		w.WriteString(r.topic)
		k = binary.PutUvarint(hdr[:], uint64(len(r.value)))
		w.Write(hdr[:k])
		w.Write(r.value)
		n++
		bytes += int64(len(r.value))
	}

	fmt.Printf("{\"encoded\":%d,\"bytes\":%d}\n", n, bytes)
}

func runReplay(cl *kgo.Client, in string) {
	f, err := os.Open(in)
	if err != nil {
		panic(err)
	}
	defer f.Close()

	r := bufio.NewReaderSize(f, 4<<20)
	ctx := context.Background()
	start := time.Now()

	var produced, failed atomic.Int64
	for {
		tl, err := binary.ReadUvarint(r)
		if err == io.EOF {
			break
		}
		if err != nil {
			panic(err)
		}
		topic := make([]byte, tl)
		if _, err := io.ReadFull(r, topic); err != nil {
			panic(err)
		}
		vl, err := binary.ReadUvarint(r)
		if err != nil {
			panic(err)
		}
		value := make([]byte, vl)
		if _, err := io.ReadFull(r, value); err != nil {
			panic(err)
		}

		cl.Produce(ctx, &kgo.Record{Topic: string(topic), Value: value}, func(_ *kgo.Record, err error) {
			if err != nil {
				failed.Add(1)
			} else {
				produced.Add(1)
			}
		})
	}

	if err := cl.Flush(ctx); err != nil {
		panic(err)
	}

	fmt.Printf("{\"produced\":%d,\"failed\":%d,\"seconds\":%.1f}\n", produced.Load(), failed.Load(), time.Since(start).Seconds())
}
