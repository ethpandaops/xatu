package main

import (
	"bufio"
	"context"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"math/big"
	"net"
	"os"
	"time"

	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/p2p/enode"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/status"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func offCurveEnode() (string, error) {
	key, err := crypto.GenerateKey()
	if err != nil {
		return "", err
	}

	pub := crypto.FromECDSAPub(&key.PublicKey)[1:]
	y := new(big.Int).Add(new(big.Int).SetBytes(pub[32:]), big.NewInt(1))
	y.FillBytes(pub[32:])

	return fmt.Sprintf("enode://%s@10.200.0.1:30303", hex.EncodeToString(pub)), nil
}

func validEnode(n int) (string, error) {
	key, err := crypto.GenerateKey()
	if err != nil {
		return "", err
	}

	return enode.NewV4(&key.PublicKey, net.IPv4(10, 201, byte(n>>8), byte(n)), 30303, 30303).URLv4(), nil
}

type recordsResult struct {
	Invalid      string `json:"invalid"`
	GoParseError string `json:"go_parse_error"`
	ValidOffered int    `json:"valid_offered"`
	GRPCCode     string `json:"grpc_code"`
	GRPCMessage  string `json:"grpc_message,omitempty"`
	InvalidAt    int    `json:"invalid_at"`
}

func runRecords(args []string) error {
	fs := flag.NewFlagSet("records", flag.ExitOnError)
	addr := fs.String("grpc", "127.0.0.1:19300", "coordinator gRPC address")
	count := fs.Int("count", 10, "valid records in the batch, half ENRs and half enode URLs")
	validPath := fs.String("valid", "node-records.valid", "file listing every valid record sent")

	if err := fs.Parse(args); err != nil {
		return err
	}

	invalid, err := offCurveEnode()
	if err != nil {
		return err
	}

	res := recordsResult{Invalid: invalid, ValidOffered: *count}
	if _, perr := enode.Parse(enode.ValidSchemes, invalid); perr != nil {
		res.GoParseError = perr.Error()
	}

	var valid []string

	for n := 0; n < *count; n++ {
		var r string
		if n%2 == 0 {
			r, err = newENR(uint64(n + 1))
		} else {
			r, err = validEnode(n)
		}

		if err != nil {
			return err
		}

		valid = append(valid, r)
	}

	res.InvalidAt = len(valid) / 2
	batch := append(append(append([]string{}, valid[:res.InvalidAt]...), invalid), valid[res.InvalidAt:]...)

	f, err := os.Create(*validPath)
	if err != nil {
		return err
	}
	defer f.Close()

	w := bufio.NewWriter(f)
	for _, r := range valid {
		fmt.Fprintln(w, r)
	}

	if err := w.Flush(); err != nil {
		return err
	}

	conn, err := grpc.NewClient(*addr, grpc.WithTransportCredentials(insecure.NewCredentials()))
	if err != nil {
		return err
	}
	defer conn.Close()

	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()

	_, err = xatu.NewCoordinatorClient(conn).CreateNodeRecords(ctx, &xatu.CreateNodeRecordsRequest{NodeRecords: batch})
	res.GRPCCode = status.Code(err).String()

	if err != nil {
		res.GRPCMessage = status.Convert(err).Message()
	}

	return json.NewEncoder(os.Stdout).Encode(res)
}
