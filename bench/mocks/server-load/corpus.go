package main

import (
	"bufio"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"io"
	"log"
	"math/rand"
	"os"

	"google.golang.org/protobuf/proto"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func corpusBatches(path string, payloads, size int) []*xatu.CreateEventsRequest {
	f, err := os.Open(path)
	if err != nil {
		log.Fatal(err)
	}
	defer f.Close()

	r := bufio.NewReaderSize(f, 4<<20)
	need := payloads * size
	events := make([]*xatu.DecoratedEvent, 0, need)
	rng := rand.New(rand.NewSource(int64(need)))

	for len(events) < need {
		if _, err := readField(r); err != nil {
			if errors.Is(err, io.EOF) {
				break
			}

			log.Fatal(err)
		}

		value, err := readField(r)
		if err != nil {
			log.Fatal(err)
		}

		ev := &xatu.DecoratedEvent{}
		if err := proto.Unmarshal(value, ev); err != nil {
			log.Fatal(err)
		}

		if ev.GetEvent().GetName() == xatu.Event_MEMPOOL_TRANSACTION_V2 {
			tx := make([]byte, 200)
			rng.Read(tx)
			ev.Data = &xatu.DecoratedEvent_MempoolTransactionV2{MempoolTransactionV2: "0x" + hex.EncodeToString(tx)}
		}

		events = append(events, ev)
	}

	if len(events) < need {
		log.Fatalf("corpus %s has %d events, need %d", path, len(events), need)
	}

	reqs := make([]*xatu.CreateEventsRequest, payloads)
	for i := range reqs {
		reqs[i] = &xatu.CreateEventsRequest{Events: events[i*size : (i+1)*size]}
	}

	return reqs
}

func readField(r *bufio.Reader) ([]byte, error) {
	n, err := binary.ReadUvarint(r)
	if err != nil {
		return nil, err
	}

	b := make([]byte, n)
	_, err = io.ReadFull(r, b)

	return b, err
}
