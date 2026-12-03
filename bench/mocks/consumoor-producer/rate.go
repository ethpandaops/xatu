package main

import (
	"bufio"
	"context"
	"encoding/binary"
	"fmt"
	"io"
	"os"
	"strconv"
	"strings"
	"sync/atomic"
	"time"

	"github.com/twmb/franz-go/pkg/kadm"
	"github.com/twmb/franz-go/pkg/kgo"
)

const benchSegmentBytes = "67108864"

type corpusReader struct {
	f   *os.File
	r   *bufio.Reader
	pos int64
}

func openCorpus(path string, pos int64) *corpusReader {
	f, err := os.Open(path)
	if err != nil {
		panic(err)
	}
	c := &corpusReader{f: f}
	c.seek(pos)

	return c
}

func (c *corpusReader) seek(pos int64) {
	if _, err := c.f.Seek(pos, io.SeekStart); err != nil {
		panic(err)
	}
	c.r = bufio.NewReaderSize(c.f, 4<<20)
	c.pos = pos
}

func (c *corpusReader) next() (string, []byte) {
	tl, err := binary.ReadUvarint(c.r)
	if err == io.EOF && c.pos > 0 {
		c.seek(0)

		return c.next()
	}
	if err != nil {
		panic(err)
	}
	topic := make([]byte, tl)
	if _, err := io.ReadFull(c.r, topic); err != nil {
		panic(err)
	}
	vl, err := binary.ReadUvarint(c.r)
	if err != nil {
		panic(err)
	}
	value := make([]byte, vl)
	if _, err := io.ReadFull(c.r, value); err != nil {
		panic(err)
	}
	var hdr [binary.MaxVarintLen64]byte
	c.pos += int64(binary.PutUvarint(hdr[:], tl)) + int64(tl) + int64(binary.PutUvarint(hdr[:], vl)) + int64(vl)

	return string(topic), value
}

func runRate(cl *kgo.Client, in, statePath string, rate, seconds float64) {
	var pos int64
	if b, err := os.ReadFile(statePath); err == nil {
		pos, _ = strconv.ParseInt(strings.TrimSpace(string(b)), 10, 64)
	}
	corpus := openCorpus(in, pos)
	defer corpus.f.Close()

	ctx := context.Background()
	var produced, failed atomic.Int64
	done := func(_ *kgo.Record, err error) {
		if err != nil {
			failed.Add(1)
		} else {
			produced.Add(1)
		}
	}

	start := time.Now()
	duration := time.Duration(seconds * float64(time.Second))
	var sent int64
	tick := time.NewTicker(5 * time.Millisecond)
	defer tick.Stop()
	for now := range tick.C {
		elapsed := now.Sub(start)
		if elapsed > duration {
			elapsed = duration
		}
		for target := int64(rate * elapsed.Seconds()); sent < target; sent++ {
			topic, value := corpus.next()
			cl.Produce(ctx, &kgo.Record{Topic: topic, Value: value}, done)
		}
		if elapsed >= duration {
			break
		}
	}
	sendSeconds := time.Since(start).Seconds()
	if err := cl.Flush(ctx); err != nil {
		panic(err)
	}
	if err := os.WriteFile(statePath, []byte(strconv.FormatInt(corpus.pos, 10)), 0o644); err != nil {
		panic(err)
	}

	total := time.Since(start).Seconds()
	fmt.Printf("{\"offered_eps\":%.0f,\"produced\":%d,\"failed\":%d,\"send_seconds\":%.2f,\"seconds\":%.2f,\"produced_eps\":%.1f}\n",
		rate, produced.Load(), failed.Load(), sendSeconds, total, float64(produced.Load())/total)
}

func benchGroups(ctx context.Context, adm *kadm.Client, prefix, groupPrefix string) ([]string, []string) {
	listed, err := adm.ListTopics(ctx)
	if err != nil {
		panic(err)
	}
	var topics, groups []string
	for _, t := range listed.Names() {
		if strings.HasPrefix(t, prefix) {
			topics = append(topics, t)
			groups = append(groups, groupPrefix+"-"+t)
		}
	}

	return topics, groups
}

func runLag(cl *kgo.Client, prefix, groupPrefix string, trim bool) {
	ctx := context.Background()
	adm := kadm.NewClient(cl)
	_, groups := benchGroups(ctx, adm, prefix, groupPrefix)

	lags, err := adm.Lag(ctx, groups...)
	if err != nil {
		panic(err)
	}

	var total int64
	committed := kadm.Offsets{}
	for _, g := range lags {
		for _, l := range g.Lag.Sorted() {
			if l.Err != nil || l.Lag < 0 {
				continue
			}
			total += l.Lag
			if l.Commit.At > l.Start.Offset {
				committed.Add(kadm.Offset{Topic: l.Topic, Partition: l.Partition, At: l.Commit.At, LeaderEpoch: -1})
			}
		}
	}

	if trim && len(committed) > 0 {
		if _, err := adm.DeleteRecords(ctx, committed); err != nil {
			panic(err)
		}
	}
	fmt.Println(total)
}

func setSegmentBytes(ctx context.Context, adm *kadm.Client, topics []string) {
	if len(topics) == 0 {
		return
	}
	v := benchSegmentBytes
	if _, err := adm.AlterTopicConfigs(ctx, []kadm.AlterConfig{{Op: kadm.SetConfig, Name: "segment.bytes", Value: &v}}, topics...); err != nil {
		panic(err)
	}
}
