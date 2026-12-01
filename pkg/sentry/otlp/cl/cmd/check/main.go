// Command check validates a bounded JSON array of canonical CL records exported
// from ClickHouse. It reconciles unordered contexts/receipts and exact retries;
// it does not modify data, adjust clocks or infer causal publication paths.
package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"os"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
)

func main() {
	if err := run(); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
func run() error {
	const maxBytes = 64 << 20

	data, err := io.ReadAll(io.LimitReader(os.Stdin, maxBytes+1))
	if err != nil {
		return err
	}

	if len(data) > maxBytes {
		return fmt.Errorf("analysis window exceeds %d bytes", maxBytes)
	}

	var records []map[string]any
	// json.Number avoids rounding event_seq or numeric object metadata.
	decoder := json.NewDecoder(bytes.NewReader(data))
	decoder.UseNumber()

	if decodeErr := decoder.Decode(&records); decodeErr != nil {
		return decodeErr
	}

	var extra any
	if err = decoder.Decode(&extra); err != io.EOF {
		return fmt.Errorf("expected one JSON array, trailing input: %v", err)
	}

	if len(records) > 100000 {
		return fmt.Errorf("analysis window exceeds 100000 records")
	}

	result, err := cl.CheckSequence(records)
	if err != nil {
		return err
	}

	return json.NewEncoder(os.Stdout).Encode(result)
}
