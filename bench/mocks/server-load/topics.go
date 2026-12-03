package main

import (
	"errors"
	"fmt"
	"strings"
	"time"

	"github.com/IBM/sarama"
)

func split(list string) []string {
	out := []string{}

	for _, t := range strings.Split(list, ",") {
		if t = strings.TrimSpace(t); t != "" {
			out = append(out, t)
		}
	}

	return out
}

func adminTopics(brokers, create, remove string) error {
	cfg := sarama.NewConfig()
	cfg.Version = sarama.V3_6_0_0

	admin, err := sarama.NewClusterAdmin(strings.Split(brokers, ","), cfg)
	if err != nil {
		return err
	}
	defer admin.Close()

	for _, t := range split(remove) {
		if err := admin.DeleteTopic(t); err != nil && !errors.Is(err, sarama.ErrUnknownTopicOrPartition) {
			return fmt.Errorf("delete %s: %w", t, err)
		}
	}

	topics := split(create)
	retention := "67108864"
	segment := "33554432"

	for _, t := range topics {
		err := admin.CreateTopic(t, &sarama.TopicDetail{
			NumPartitions:     4,
			ReplicationFactor: 1,
			ConfigEntries:     map[string]*string{"retention.bytes": &retention, "segment.bytes": &segment},
		}, false)
		if err != nil && !errors.Is(err, sarama.ErrTopicAlreadyExists) {
			return fmt.Errorf("create %s: %w", t, err)
		}
	}

	if len(topics) == 0 {
		return nil
	}

	client, err := sarama.NewClient(strings.Split(brokers, ","), cfg)
	if err != nil {
		return err
	}
	defer client.Close()

	deadline := time.Now().Add(60 * time.Second)

	for _, t := range topics {
		for {
			_ = client.RefreshMetadata(t)

			parts, err := client.Partitions(t)
			ready := err == nil && len(parts) > 0

			for _, p := range parts {
				if _, lerr := client.Leader(t, p); lerr != nil {
					ready = false
				}
			}

			if ready {
				break
			}

			if time.Now().After(deadline) {
				return fmt.Errorf("topic %s not ready", t)
			}

			time.Sleep(200 * time.Millisecond)
		}
	}

	return nil
}
