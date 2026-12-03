package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/signal"
	"sort"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/twmb/franz-go/pkg/kadm"
	"github.com/twmb/franz-go/pkg/kerr"
	"github.com/twmb/franz-go/pkg/kgo"
	"github.com/twmb/franz-go/pkg/kmsg"
)

const blockerMarker = "xatu-bench-blocker"

type blockBalancer struct {
	name        string
	cooperative bool
}

func (b blockBalancer) ProtocolName() string { return b.name }

func (b blockBalancer) IsCooperative() bool { return b.cooperative }

func (blockBalancer) JoinGroupMetadata(interests []string, current map[string][]int32, _ int32) []byte {
	meta := kmsg.NewConsumerMemberMetadata()
	meta.Version = 1
	meta.Topics = interests
	meta.UserData = []byte(blockerMarker)

	topics := make([]string, 0, len(current))
	for t := range current {
		topics = append(topics, t)
	}
	sort.Strings(topics)
	for _, t := range topics {
		owned := kmsg.NewConsumerMemberMetadataOwnedPartition()
		owned.Topic = t
		owned.Partitions = current[t]
		meta.OwnedPartitions = append(meta.OwnedPartitions, owned)
	}

	return meta.AppendTo(nil)
}

func (blockBalancer) ParseSyncAssignment(assignment []byte) (map[string][]int32, error) {
	return kgo.ParseConsumerSyncAssignment(assignment)
}

func (b blockBalancer) MemberBalancer(members []kmsg.JoinGroupResponseMember) (kgo.GroupMemberBalancer, map[string]struct{}, error) {
	cb, err := kgo.NewConsumerBalancer(b, members)
	if err != nil {
		return nil, nil, err
	}

	return cb, cb.MemberTopics(), nil
}

func (blockBalancer) Balance(cb *kgo.ConsumerBalancer, topics map[string]int32) kgo.IntoSyncAssignment {
	var self *kmsg.JoinGroupResponseMember
	cb.EachMember(func(m *kmsg.JoinGroupResponseMember, meta *kmsg.ConsumerMemberMetadata) {
		if string(meta.UserData) == blockerMarker {
			self = m
		}
	})
	if self == nil {
		cb.SetError(errors.New("blocker is not a group member"))

		return nil
	}

	plan := cb.NewPlan()
	for t, n := range topics {
		for p := int32(0); p < n; p++ {
			plan.AddPartition(self, t, p)
		}
	}

	return plan
}

func runBlock(brokers []string, prefix, groupPrefix string) {
	ctx := context.Background()
	admin, err := kgo.NewClient(kgo.SeedBrokers(brokers...))
	if err != nil {
		panic(err)
	}
	listed, err := kadm.NewClient(admin).ListTopics(ctx)
	if err != nil {
		panic(err)
	}
	admin.Close()

	var topics []string
	partitions := map[string]int{}
	for _, t := range listed.Sorted() {
		if strings.HasPrefix(t.Topic, prefix) {
			topics = append(topics, t.Topic)
			partitions[t.Topic] = len(t.Partitions)
		}
	}
	if len(topics) == 0 {
		panic("no topics with prefix " + prefix)
	}

	balancers := kgo.Balancers(
		blockBalancer{name: "cooperative-sticky", cooperative: true},
		blockBalancer{name: "range"},
		blockBalancer{name: "roundrobin"},
	)

	var (
		mu       sync.Mutex
		owned    = map[string]int{}
		clients  []*kgo.Client
		readyCh  = make(chan struct{})
		readyOne sync.Once
	)
	for _, topic := range topics {
		cl, err := kgo.NewClient(
			kgo.SeedBrokers(brokers...),
			kgo.ConsumerGroup(groupPrefix+"-"+topic),
			kgo.ConsumeTopics(topic),
			balancers,
			kgo.DisableAutoCommit(),
			kgo.ConsumeResetOffset(kgo.NewOffset().AtEnd()),
			kgo.OnPartitionsAssigned(func(_ context.Context, _ *kgo.Client, m map[string][]int32) {
				mu.Lock()
				defer mu.Unlock()
				owned[topic] += len(m[topic])
				for _, t := range topics {
					if owned[t] < partitions[t] {
						return
					}
				}
				readyOne.Do(func() { close(readyCh) })
			}),
			kgo.OnPartitionsRevoked(func(_ context.Context, _ *kgo.Client, m map[string][]int32) {
				mu.Lock()
				defer mu.Unlock()
				owned[topic] -= len(m[topic])
			}),
		)
		if err != nil {
			panic(err)
		}
		cl.PauseFetchTopics(topic)
		clients = append(clients, cl)
	}

	start := time.Now()
	select {
	case <-readyCh:
	case <-time.After(60 * time.Second):
		panic("blocker did not own every partition within 60s")
	}
	fmt.Printf("{\"blocking_groups\":%d,\"seconds\":%.1f}\n", len(clients), time.Since(start).Seconds())

	sig := make(chan os.Signal, 1)
	signal.Notify(sig, syscall.SIGTERM, syscall.SIGINT, syscall.SIGUSR1)
	received := <-sig

	start = time.Now()
	if received == syscall.SIGUSR1 {
		commitEnd(brokers, topics, clients)
	}
	var wg sync.WaitGroup
	for _, cl := range clients {
		wg.Add(1)
		go func(cl *kgo.Client) {
			defer wg.Done()
			cl.Close()
		}(cl)
	}
	wg.Wait()
	fmt.Printf("{\"released_groups\":%d,\"seconds\":%.2f}\n", len(clients), time.Since(start).Seconds())
}

func commitEnd(brokers, topics []string, clients []*kgo.Client) {
	ctx := context.Background()
	admin, err := kgo.NewClient(kgo.SeedBrokers(brokers...))
	if err != nil {
		panic(err)
	}
	defer admin.Close()
	ends, err := kadm.NewClient(admin).ListEndOffsets(ctx, topics...)
	if err != nil {
		panic(err)
	}

	for i, topic := range topics {
		offsets := map[string]map[int32]kgo.EpochOffset{topic: {}}
		ends.Each(func(o kadm.ListedOffset) {
			if o.Topic == topic {
				offsets[topic][o.Partition] = kgo.EpochOffset{Epoch: -1, Offset: o.Offset}
			}
		})
		var commitErr error
		clients[i].CommitOffsetsSync(ctx, offsets, func(_ *kgo.Client, _ *kmsg.OffsetCommitRequest, resp *kmsg.OffsetCommitResponse, err error) {
			if err != nil {
				commitErr = err

				return
			}
			for _, t := range resp.Topics {
				for _, p := range t.Partitions {
					if e := kerr.ErrorForCode(p.ErrorCode); e != nil {
						commitErr = e
					}
				}
			}
		})
		if commitErr != nil {
			panic(fmt.Sprintf("committing end offsets for %s: %v", topic, commitErr))
		}
	}
}

func runBacklog(cl *kgo.Client, prefix string) {
	ctx := context.Background()
	adm := kadm.NewClient(cl)
	listed, err := adm.ListTopics(ctx)
	if err != nil {
		panic(err)
	}

	var topics []string
	for _, t := range listed.Names() {
		if strings.HasPrefix(t, prefix) {
			topics = append(topics, t)
		}
	}
	if len(topics) == 0 {
		fmt.Println(0)

		return
	}

	starts, err := adm.ListStartOffsets(ctx, topics...)
	if err != nil {
		panic(err)
	}
	ends, err := adm.ListEndOffsets(ctx, topics...)
	if err != nil {
		panic(err)
	}

	var total int64
	ends.Each(func(o kadm.ListedOffset) {
		if s, ok := starts.Lookup(o.Topic, o.Partition); ok {
			total += o.Offset - s.Offset
		}
	})
	fmt.Println(total)
}
