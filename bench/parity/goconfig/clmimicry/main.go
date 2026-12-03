package main

import (
	"fmt"
	"os"

	"github.com/ethpandaops/xatu/rust/bench/mocks/cl-mimicry-go/harness"
	"github.com/ethpandaops/xatu/rust/bench/parity/goconfig/walk"
)

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: goconfig-clmimicry <config.yaml>")
		os.Exit(2)
	}

	conf, err := walk.DecodeInto(os.Args[1], &harness.Config{}, false, false)
	if err == nil {
		err = walk.Print(conf)
	}

	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
