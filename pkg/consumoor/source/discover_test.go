package source

import (
	"context"
	"fmt"
	"regexp"
	"sync/atomic"
	"testing"
	"time"

	"github.com/creasty/defaults"
	"github.com/sirupsen/logrus"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"
	"github.com/testcontainers/testcontainers-go"
	tckafka "github.com/testcontainers/testcontainers-go/modules/kafka"
	"github.com/twmb/franz-go/pkg/kadm"
	"github.com/twmb/franz-go/pkg/kgo"
	"github.com/twmb/franz-go/pkg/kmsg"

	"github.com/ethpandaops/xatu/pkg/clickhouse"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// toMetadataTopics converts a slice of topic name strings into
// kmsg.MetadataResponseTopic values for use in matchTopics tests.
func toMetadataTopics(names []string) []kmsg.MetadataResponseTopic {
	out := make([]kmsg.MetadataResponseTopic, 0, len(names))

	for _, n := range names {
		name := n // capture for pointer

		t := kmsg.NewMetadataResponseTopic()
		t.Topic = &name

		out = append(out, t)
	}

	return out
}

func TestMatchTopics(t *testing.T) {
	tests := []struct {
		name     string
		patterns []string
		topics   []string
		want     []string
	}{
		{
			name:     "single pattern matches multiple topics",
			patterns: []string{`^xatu\.cannon\.`},
			topics: []string{
				"xatu.cannon.beacon_block",
				"xatu.cannon.beacon_blob_sidecar",
				"xatu.sentry.beacon_head",
			},
			want: []string{
				"xatu.cannon.beacon_blob_sidecar",
				"xatu.cannon.beacon_block",
			},
		},
		{
			name:     "multiple patterns with overlap deduplicates",
			patterns: []string{`^xatu\.cannon\.`, `beacon_block`},
			topics: []string{
				"xatu.cannon.beacon_block",
				"xatu.cannon.beacon_blob_sidecar",
				"xatu.sentry.beacon_block",
			},
			want: []string{
				"xatu.cannon.beacon_blob_sidecar",
				"xatu.cannon.beacon_block",
				"xatu.sentry.beacon_block",
			},
		},
		{
			name:     "pattern matches nothing",
			patterns: []string{`^nonexistent\.`},
			topics: []string{
				"xatu.cannon.beacon_block",
				"xatu.sentry.beacon_head",
			},
			want: []string{},
		},
		{
			name:     "empty patterns match nothing",
			patterns: []string{},
			topics: []string{
				"xatu.cannon.beacon_block",
			},
			want: []string{},
		},
		{
			name:     "empty topics returns empty",
			patterns: []string{`.*`},
			topics:   []string{},
			want:     []string{},
		},
		{
			name:     "results are sorted lexicographically",
			patterns: []string{`.*`},
			topics:   []string{"z_topic", "a_topic", "m_topic"},
			want:     []string{"a_topic", "m_topic", "z_topic"},
		},
		{
			name:     "exact match pattern",
			patterns: []string{`^xatu\.cannon\.beacon_block$`},
			topics: []string{
				"xatu.cannon.beacon_block",
				"xatu.cannon.beacon_block_v2",
			},
			want: []string{"xatu.cannon.beacon_block"},
		},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			compiled := make([]*regexp.Regexp, 0, len(tt.patterns))
			for _, p := range tt.patterns {
				compiled = append(compiled, regexp.MustCompile(p))
			}

			got := matchTopics(toMetadataTopics(tt.topics), compiled)

			if len(tt.want) == 0 {
				assert.Empty(t, got)
			} else {
				assert.Equal(t, tt.want, got)
			}
		})
	}
}

func TestDiscoverTopics_NilConfig(t *testing.T) {
	_, err := DiscoverTopics(context.TODO(), nil)

	require.Error(t, err)
	assert.Contains(t, err.Error(), "nil kafka config")
}

func TestDiscoverTopics_InvalidRegex(t *testing.T) {
	cfg := &KafkaConfig{
		Brokers: []string{"localhost:9092"},
		Topics:  []string{"[invalid"},
	}

	_, err := DiscoverTopics(context.TODO(), cfg)

	require.Error(t, err)
	assert.Contains(t, err.Error(), "compiling topic pattern")
}

func TestStartOffsetsReadsNewTopicsFromEarliest(t *testing.T) {
	ctx := context.Background()

	container, err := tckafka.Run(ctx, "confluentinc/confluent-local:7.5.0", tckafka.WithClusterID("test-cluster"))
	testcontainers.CleanupContainer(t, container)
	require.NoError(t, err)

	brokers, err := container.Brokers(ctx)
	require.NoError(t, err)

	producer, err := kgo.NewClient(kgo.SeedBrokers(brokers...), kgo.AllowAutoTopicCreation())
	require.NoError(t, err)

	defer producer.Close()

	now := time.Now()
	produce := func(topic string, at time.Time, count int) {
		for i := range count {
			event := mustEventJSON(t, fmt.Sprintf("%s-%d", topic, i), xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD)
			require.NoError(t, producer.ProduceSync(ctx, &kgo.Record{Topic: topic, Value: event, Timestamp: at}).FirstErr())
		}
	}

	produce("new-topic", now, 5)
	produce("old-topic", now.Add(-48*time.Hour), 1)
	produce("old-topic", now, 5)
	produce("trimmed-topic", now, 5)

	admin := kadm.NewClient(producer)
	_, err = admin.CreateTopic(ctx, 1, 1, nil, "empty-topic")
	require.NoError(t, err)

	var trim kadm.Offsets
	trim.AddOffset("trimmed-topic", 0, 2, -1)
	trimmed, err := admin.DeleteRecords(ctx, trim)
	require.NoError(t, err)
	require.NoError(t, trimmed.Error())

	cfg := &KafkaConfig{
		Brokers:        brokers,
		OffsetDefault:  OffsetLatest,
		NewTopicMaxAge: 24 * time.Hour,
	}

	offsets, err := StartOffsets(ctx, cfg, []string{"new-topic", "old-topic", "trimmed-topic", "empty-topic"}, now)
	require.NoError(t, err)
	assert.Equal(t, map[string]string{
		"new-topic":     OffsetEarliest,
		"old-topic":     OffsetLatest,
		"trimmed-topic": OffsetLatest,
		"empty-topic":   OffsetEarliest,
	}, offsets)

	streamCfg := &KafkaConfig{}
	require.NoError(t, defaults.Set(streamCfg))
	streamCfg.Brokers = brokers
	streamCfg.Topics = []string{"^new-topic$"}
	streamCfg.ConsumerGroup = "test-new-topic"
	streamCfg.OffsetDefault = offsets["new-topic"]
	streamCfg.MaxInFlight = 1
	streamCfg.OutputBatchPeriod = 100 * time.Millisecond

	writer := &countingWriter{}
	stream, err := NewBenthosStream(
		logrus.New(), "warn", streamCfg, newTestMetrics(),
		newRouter(t, []route.Route{testRoute{eventName: xatu.Event_BEACON_API_ETH_V1_EVENTS_HEAD, table: "head"}}),
		writer, false, GroupRetryConfig{},
	)
	require.NoError(t, err)

	runCtx, cancel := context.WithCancel(ctx)
	done := make(chan struct{})

	go func() {
		defer close(done)

		_ = stream.Run(runCtx)
	}()

	assert.Eventually(t, func() bool { return writer.events.Load() == 5 }, 30*time.Second, 100*time.Millisecond)

	cancel()
	<-done
}

type countingWriter struct {
	testWriter
	events atomic.Int64
}

func (w *countingWriter) FlushTableEvents(_ context.Context, tableEvents map[string][]*xatu.DecoratedEvent) *clickhouse.FlushResult {
	for _, events := range tableEvents {
		w.events.Add(int64(len(events)))
	}

	return &clickhouse.FlushResult{}
}
