package source

import (
	"context"
	"fmt"
	"regexp"
	"sort"
	"time"

	"github.com/twmb/franz-go/pkg/kadm"
	"github.com/twmb/franz-go/pkg/kgo"
	"github.com/twmb/franz-go/pkg/kmsg"
)

// DiscoverTopics queries Kafka metadata and returns topic names that match
// at least one of the configured regex patterns, sorted alphabetically.
func DiscoverTopics(
	ctx context.Context,
	cfg *KafkaConfig,
) ([]string, error) {
	if cfg == nil {
		return nil, fmt.Errorf("nil kafka config")
	}

	patterns, err := compileTopicPatterns(cfg.Topics)
	if err != nil {
		return nil, err
	}

	cl, err := newClient(cfg)
	if err != nil {
		return nil, fmt.Errorf("creating discovery client: %w", err)
	}
	defer cl.Close()

	req := kmsg.NewMetadataRequest()

	resp, err := req.RequestWith(ctx, cl)
	if err != nil {
		return nil, fmt.Errorf("fetching kafka metadata: %w", err)
	}

	return matchTopics(resp.Topics, patterns), nil
}

// StartOffsets returns the start offset (earliest or latest) each topic's
// consumer group uses when it has no committed offset. With OffsetDefault
// latest and a positive NewTopicMaxAge, a topic starts at earliest when every
// partition is either empty or has never had records deleted and holds no
// record older than NewTopicMaxAge, so its first record was produced within
// NewTopicMaxAge. A topic that retention has trimmed is never treated as new.
func StartOffsets(
	ctx context.Context,
	cfg *KafkaConfig,
	topics []string,
	now time.Time,
) (map[string]string, error) {
	offsets := make(map[string]string, len(topics))
	for _, t := range topics {
		offsets[t] = cfg.OffsetDefault
	}

	if cfg.OffsetDefault != OffsetLatest || cfg.NewTopicMaxAge == 0 || len(topics) == 0 {
		return offsets, nil
	}

	cl, err := newClient(cfg)
	if err != nil {
		return nil, fmt.Errorf("creating offsets client: %w", err)
	}
	defer cl.Close()

	adm := kadm.NewClient(cl)

	starts, err := adm.ListStartOffsets(ctx, topics...)
	if err == nil {
		err = starts.Error()
	}

	if err != nil {
		return nil, fmt.Errorf("listing start offsets: %w", err)
	}

	ends, err := adm.ListEndOffsets(ctx, topics...)
	if err == nil {
		err = ends.Error()
	}

	if err != nil {
		return nil, fmt.Errorf("listing end offsets: %w", err)
	}

	cutoff := now.Add(-cfg.NewTopicMaxAge).UnixMilli()

	afterCutoff, err := adm.ListOffsetsAfterMilli(ctx, cutoff, topics...)
	if err == nil {
		err = afterCutoff.Error()
	}

	if err != nil {
		return nil, fmt.Errorf("listing offsets after %s: %w", cfg.NewTopicMaxAge, err)
	}

	old := make(map[string]bool, len(topics))

	starts.Each(func(start kadm.ListedOffset) {
		end, ok := ends.Lookup(start.Topic, start.Partition)
		if ok && end.Offset == start.Offset {
			return
		}

		after, ok := afterCutoff.Lookup(start.Topic, start.Partition)
		if !ok || start.Offset != 0 || after.Offset != 0 {
			old[start.Topic] = true
		}
	})

	for _, t := range topics {
		if !old[t] {
			offsets[t] = OffsetEarliest
		}
	}

	return offsets, nil
}

func newClient(cfg *KafkaConfig) (*kgo.Client, error) {
	opts := []kgo.Opt{
		kgo.SeedBrokers(cfg.Brokers...),
	}

	if cfg.TLS.Enabled {
		tlsCfg, err := cfg.TLS.Build()
		if err != nil {
			return nil, fmt.Errorf("building TLS config: %w", err)
		}

		opts = append(opts, kgo.DialTLSConfig(tlsCfg))
	}

	if cfg.SASLConfig != nil {
		mechanism, err := franzSASLMechanism(cfg.SASLConfig)
		if err != nil {
			return nil, fmt.Errorf("configuring SASL: %w", err)
		}

		opts = append(opts, kgo.SASL(mechanism))
	}

	return kgo.NewClient(opts...)
}

// compileTopicPatterns compiles the topic regex strings into regexp objects.
func compileTopicPatterns(topics []string) ([]*regexp.Regexp, error) {
	patterns := make([]*regexp.Regexp, 0, len(topics))

	for _, t := range topics {
		re, err := regexp.Compile(t)
		if err != nil {
			return nil, fmt.Errorf(
				"compiling topic pattern %q: %w", t, err,
			)
		}

		patterns = append(patterns, re)
	}

	return patterns, nil
}

// matchTopics filters Kafka metadata topics against compiled regex patterns
// and returns sorted, deduplicated topic names.
func matchTopics(
	topics []kmsg.MetadataResponseTopic,
	patterns []*regexp.Regexp,
) []string {
	seen := make(map[string]struct{}, len(topics))
	matched := make([]string, 0, len(topics))

	for _, t := range topics {
		name := ""
		if t.Topic != nil {
			name = *t.Topic
		}

		if name == "" {
			continue
		}

		if _, ok := seen[name]; ok {
			continue
		}

		for _, re := range patterns {
			if re.MatchString(name) {
				seen[name] = struct{}{}
				matched = append(matched, name)

				break
			}
		}
	}

	sort.Strings(matched)

	return matched
}
