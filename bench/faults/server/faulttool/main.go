// Command faulttool drives the server fault scenarios: a CreateEvents load
// generator that gives every event a unique id and records which ids were
// acknowledged, an HTTP output sink that records every id it receives and can
// be made slow, failing or unreachable, and a Kafka reader that counts the ids
// in a topic.
package main

import (
	"fmt"
	"os"
)

func main() {
	if len(os.Args) < 2 {
		fmt.Fprintln(os.Stderr, "usage: faulttool load|sink|coord|records|kafka-topic|kafka-ids|tally [flags]")
		os.Exit(2)
	}

	cmd, args := os.Args[1], os.Args[2:]

	var err error

	switch cmd {
	case "load":
		err = runLoad(args)
	case "sink":
		err = runSink(args)
	case "kafka-topic":
		err = runKafkaTopic(args)
	case "kafka-ids":
		err = runKafkaIDs(args)
	case "coord":
		err = runCoord(args)
	case "records":
		err = runRecords(args)
	case "tally":
		err = runTally(args)
	default:
		err = fmt.Errorf("unknown command %q", cmd)
	}

	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
