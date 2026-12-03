package main

import (
	"bufio"
	"errors"
	"flag"
	"fmt"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/IBM/sarama"
)

func kafkaConfig() *sarama.Config {
	cfg := sarama.NewConfig()
	cfg.Version = sarama.V3_6_0_0
	cfg.Consumer.Return.Errors = true

	return cfg
}

func runKafkaTopic(args []string) error {
	fs := flag.NewFlagSet("kafka-topic", flag.ExitOnError)
	brokers := fs.String("brokers", "127.0.0.1:9092", "kafka brokers")
	topic := fs.String("topic", "", "topic to create")
	partitions := fs.Int("partitions", 4, "partitions")

	if err := fs.Parse(args); err != nil {
		return err
	}

	admin, err := sarama.NewClusterAdmin(strings.Split(*brokers, ","), kafkaConfig())
	if err != nil {
		return err
	}
	defer admin.Close()

	err = admin.CreateTopic(*topic, &sarama.TopicDetail{NumPartitions: int32(*partitions), ReplicationFactor: 1}, false)
	if err != nil && !errors.Is(err, sarama.ErrTopicAlreadyExists) {
		return err
	}

	client, err := sarama.NewClient(strings.Split(*brokers, ","), kafkaConfig())
	if err != nil {
		return err
	}
	defer client.Close()

	for deadline := time.Now().Add(60 * time.Second); time.Now().Before(deadline); time.Sleep(250 * time.Millisecond) {
		if err := client.RefreshMetadata(*topic); err != nil {
			continue
		}

		parts, err := client.Partitions(*topic)
		if err != nil || len(parts) != *partitions {
			continue
		}

		ready := true

		for _, p := range parts {
			if _, err := client.Leader(*topic, p); err != nil {
				ready = false
			}
		}

		if ready {
			return nil
		}
	}

	return fmt.Errorf("topic %s not ready", *topic)
}

func runKafkaIDs(args []string) error {
	fs := flag.NewFlagSet("kafka-ids", flag.ExitOnError)
	brokers := fs.String("brokers", "127.0.0.1:9092", "kafka brokers")
	topic := fs.String("topic", "", "topic to read")
	out := fs.String("out", "", "file to write one message key per line")

	if err := fs.Parse(args); err != nil {
		return err
	}

	client, err := sarama.NewClient(strings.Split(*brokers, ","), kafkaConfig())
	if err != nil {
		return err
	}
	defer client.Close()

	consumer, err := sarama.NewConsumerFromClient(client)
	if err != nil {
		return err
	}
	defer consumer.Close()

	parts, err := client.Partitions(*topic)
	if err != nil {
		return err
	}

	f, err := os.Create(*out)
	if err != nil {
		return err
	}
	defer f.Close()

	w := bufio.NewWriter(f)
	defer w.Flush()

	var (
		mu    sync.Mutex
		wg    sync.WaitGroup
		total int
		errs  []error
	)

	for _, p := range parts {
		hwm, err := client.GetOffset(*topic, p, sarama.OffsetNewest)
		if err != nil {
			return err
		}

		oldest, err := client.GetOffset(*topic, p, sarama.OffsetOldest)
		if err != nil {
			return err
		}

		if hwm <= oldest {
			continue
		}

		pc, err := consumer.ConsumePartition(*topic, p, oldest)
		if err != nil {
			return err
		}

		wg.Add(1)

		go func(pc sarama.PartitionConsumer, hwm int64) {
			defer wg.Done()
			defer pc.Close()

			for {
				select {
				case m := <-pc.Messages():
					mu.Lock()
					_, _ = w.Write(m.Key)
					_ = w.WriteByte('\n')
					total++
					mu.Unlock()

					if m.Offset+1 >= hwm {
						return
					}
				case err := <-pc.Errors():
					mu.Lock()
					errs = append(errs, err)
					mu.Unlock()

					return
				case <-time.After(30 * time.Second):
					mu.Lock()
					errs = append(errs, fmt.Errorf("partition %d stalled", p))
					mu.Unlock()

					return
				}
			}
		}(pc, hwm)
	}

	wg.Wait()

	if len(errs) > 0 {
		return errors.Join(errs...)
	}

	fmt.Fprintf(os.Stderr, "read %d messages from %s\n", total, *topic)

	return nil
}
