// Command reconcile checks a bounded canonical-record export before analysis.
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/traffic"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
func run() error {
	raw, err := io.ReadAll(io.LimitReader(os.Stdin, (64<<20)+1))
	if err != nil {
		return err
	}

	if len(raw) > 64<<20 {
		return fmt.Errorf("input exceeds64MiB")
	}

	var records []map[string]any

	d := json.NewDecoder(bytes.NewReader(raw))
	d.UseNumber()

	if decodeErr := d.Decode(&records); decodeErr != nil {
		return decodeErr
	}

	var extra any
	if decodeErr := d.Decode(&extra); decodeErr != io.EOF {
		return fmt.Errorf("trailing JSON input")
	}

	measured := []map[string]any{}

	for _, r := range records {
		n := traffic.Text(r, "event_name")
		if n == traffic.BandwidthContext || n == traffic.BandwidthSamples || traffic.IsInfra(n) {
			measured = append(measured, r)
		}
	}

	result, err := traffic.Reconcile(measured)
	if err != nil {
		return err
	}

	aggregate, err := traffic.CanonicalAggregates(records)
	if err != nil {
		return err
	}

	return json.NewEncoder(os.Stdout).Encode(map[string]any{"coverage": result, "canonical_aggregates": aggregate})
}
