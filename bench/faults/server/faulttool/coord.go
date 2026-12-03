package main

import (
	"bufio"
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"net"
	"os"
	"sync"
	"sync/atomic"
	"time"

	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/p2p/enode"
	"github.com/ethereum/go-ethereum/p2p/enr"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func newENR(n uint64) (string, error) {
	key, err := crypto.GenerateKey()
	if err != nil {
		return "", err
	}

	var r enr.Record

	r.Set(enr.IPv4(net.IPv4(10, byte(n>>16), byte(n>>8), byte(n))))
	r.Set(enr.TCP(30303))
	r.Set(enr.UDP(30303))
	r.SetSeq(n)

	if err := enode.SignV4(&r, key); err != nil {
		return "", err
	}

	node, err := enode.New(enode.ValidSchemes, &r)
	if err != nil {
		return "", err
	}

	return node.String(), nil
}

type coordResult struct {
	CannonUpserts      uint64            `json:"cannon_upserts"`
	CannonAcked        uint64            `json:"cannon_acked"`
	CannonLastAcked    int64             `json:"cannon_last_acked_epoch"`
	NodeRecordsOffered uint64            `json:"node_records_offered"`
	NodeRecordsAcked   uint64            `json:"node_records_acked"`
	Errors             map[string]uint64 `json:"errors"`
}

func runCoord(args []string) error {
	fs := flag.NewFlagSet("coord", flag.ExitOnError)
	addr := fs.String("grpc", "127.0.0.1:19300", "coordinator gRPC address")
	duration := fs.Duration("duration", 20*time.Second, "how long to run")
	network := fs.String("network", "fault", "cannon location network id")
	interval := fs.Duration("interval", 20*time.Millisecond, "pause between cannon upserts")
	records := fs.Int("records", 10, "node records per CreateNodeRecords request")
	recordInterval := fs.Duration("record-interval", 50*time.Millisecond, "pause between CreateNodeRecords requests")
	ackedPath := fs.String("acked", "node-records.acked", "file listing every acknowledged node record")
	timeout := fs.Duration("timeout", 10*time.Second, "per-request deadline")

	if err := fs.Parse(args); err != nil {
		return err
	}

	conn, err := grpc.NewClient(*addr, grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return err
	}
	defer conn.Close()

	client := xatu.NewCoordinatorClient(conn)

	pool := make(chan string, 4096)
	stop := make(chan struct{})

	go func() {
		for n := uint64(1); ; n++ {
			e, err := newENR(n)
			if err != nil {
				panic(err)
			}

			select {
			case pool <- e:
			case <-stop:
				return
			}
		}
	}()

	acked, err := os.Create(*ackedPath)
	if err != nil {
		return err
	}
	defer acked.Close()

	ackedW := bufio.NewWriter(acked)
	defer ackedW.Flush()

	var (
		res    coordResult
		mu     sync.Mutex
		errs   = map[string]uint64{}
		last   atomic.Int64
		wg     sync.WaitGroup
		finish = time.Now().Add(*duration)
	)

	last.Store(-1)

	fail := func(op string, err error) {
		mu.Lock()
		errs[op+":"+status.Code(err).String()]++
		mu.Unlock()
	}

	wg.Add(2)

	go func() {
		defer wg.Done()

		for epoch := int64(1); time.Now().Before(finish); epoch++ {
			ctx, cancel := context.WithTimeout(context.Background(), *timeout)
			_, err := client.UpsertCannonLocation(ctx, &xatu.UpsertCannonLocationRequest{Location: &xatu.CannonLocation{
				NetworkId: *network, Type: xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT,
				Data: &xatu.CannonLocation_EthV2BeaconBlockVoluntaryExit{EthV2BeaconBlockVoluntaryExit: &xatu.CannonLocationEthV2BeaconBlockVoluntaryExit{
					BackfillingCheckpointMarker: &xatu.BackfillingCheckpointMarker{FinalizedEpoch: uint64(epoch), BackfillEpoch: -1},
				}},
			}})

			cancel()

			atomic.AddUint64(&res.CannonUpserts, 1)

			if err != nil {
				fail("UpsertCannonLocation", err)
			} else {
				atomic.AddUint64(&res.CannonAcked, 1)
				last.Store(epoch)
			}

			time.Sleep(*interval)
		}
	}()

	go func() {
		defer wg.Done()

		for time.Now().Before(finish) {
			batch := make([]string, 0, *records)
			for len(batch) < *records {
				batch = append(batch, <-pool)
			}

			ctx, cancel := context.WithTimeout(context.Background(), *timeout)
			_, err := client.CreateNodeRecords(ctx, &xatu.CreateNodeRecordsRequest{NodeRecords: batch})

			cancel()

			atomic.AddUint64(&res.NodeRecordsOffered, uint64(len(batch)))

			if err != nil {
				fail("CreateNodeRecords", err)
			} else {
				atomic.AddUint64(&res.NodeRecordsAcked, uint64(len(batch)))

				for _, e := range batch {
					fmt.Fprintln(ackedW, e)
				}
			}

			time.Sleep(*recordInterval)
		}
	}()

	wg.Wait()
	close(stop)

	res.CannonLastAcked = last.Load()
	res.Errors = errs

	return json.NewEncoder(os.Stdout).Encode(res)
}
