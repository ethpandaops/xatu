package traffic

import (
	"bytes"
	"encoding/json"
	"os"
	"testing"

	"github.com/stretchr/testify/require"
)

func read(t *testing.T, name string, out any) {
	t.Helper()

	b, err := os.ReadFile("testdata/" + name)
	require.NoError(t, err)

	d := json.NewDecoder(bytes.NewReader(b))
	d.UseNumber()
	require.NoError(t, d.Decode(out))
}
func TestPublishedBandwidthFixtures(t *testing.T) {
	//nolint:tagliatelle // Fixtures use the published schema field names.
	var cases struct {
		Valid []struct {
			Name   string
			Record map[string]any
		}
		Invalid []struct {
			Name   string
			Record map[string]any
		}
		ValidSequences   []sequence `json:"valid_sequences"`
		InvalidSequences []sequence `json:"invalid_sequences"`
	}
	read(t, "bandwidth.conformance.json", &cases)

	for _, c := range cases.Valid {
		t.Run(c.Name, func(t *testing.T) { require.NoError(t, Validate(c.Record)) })
	}

	for _, c := range cases.Invalid {
		t.Run(c.Name, func(t *testing.T) { require.Error(t, Validate(c.Record)) })
	}

	for _, c := range cases.ValidSequences {
		t.Run(c.Name, func(t *testing.T) { _, err := Reconcile(c.Records); require.NoError(t, err) })
	}

	for _, c := range cases.InvalidSequences {
		t.Run(c.Name, func(t *testing.T) { _, err := Reconcile(c.Records); require.Error(t, err) })
	}
}

type sequence struct {
	Name    string
	Records []map[string]any
}

func TestInfraConformance(t *testing.T) {
	var cases struct {
		Cases []struct {
			Name   string
			Events []map[string]any
			Valid  bool
		}
	}
	read(t, "infra.conformance.json", &cases)

	for _, c := range cases.Cases {
		t.Run(c.Name, func(t *testing.T) {
			_, err := Reconcile(c.Events)
			if c.Valid {
				require.NoError(t, err)
			} else {
				require.Error(t, err)
			}
		})
	}
}
func TestActualCaptures(t *testing.T) {
	for _, file := range []string{"brakebear-capture.json", "lighthouse-bandwidth.json", "lighthouse-mirror.json"} {
		t.Run(file, func(t *testing.T) {
			var all []map[string]any
			read(t, file, &all)

			records := []map[string]any{}

			for _, r := range all {
				if Text(r, "event_name") == BandwidthContext || Text(r, "event_name") == BandwidthSamples || IsInfra(Text(r, "event_name")) {
					records = append(records, r)
				}
			}

			_, err := Reconcile(records)
			require.NoError(t, err)
		})
	}
}
func TestAggregateCanonicalSource(t *testing.T) {
	var records []map[string]any
	read(t, "lighthouse-mirror.json", &records)
	rows, err := CanonicalAggregates(records)
	require.NoError(t, err)
	require.Len(t, rows, 40)

	for _, r := range rows {
		require.Equal(t, "bandwidth", r.Source)
	}

	withoutNew := []map[string]any{}

	for _, r := range records {
		if Text(r, "event_name") != BandwidthSamples {
			withoutNew = append(withoutNew, r)
		}
	}

	rows, err = CanonicalAggregates(withoutNew)
	require.NoError(t, err)
	require.Len(t, rows, 40)

	for _, r := range rows {
		require.Equal(t, "legacy", r.Source)
	}

	withoutPQContext := []map[string]any{}

	for _, r := range withoutNew {
		if Text(r, "event_name") != "pq.context" {
			withoutPQContext = append(withoutPQContext, r)
		}
	}

	rows, err = CanonicalAggregates(withoutPQContext)
	require.NoError(t, err)

	for _, r := range rows {
		require.Equal(t, "unknown", r.Source)
	}
	// Complete mirror disagreements are rejected rather than choosing a larger count.
	for _, r := range records {
		if Text(r, "event_name") == "pq.aggregate_traffic" {
			bucket := Map(List(Obj(r, "data"), "buckets")[0])
			Obj(bucket, "rx")["payload_bytes"] = json.Number("999")
			Obj(bucket, "rx")["message_copies"] = json.Number("1")

			break
		}
	}

	_, err = CanonicalAggregates(records)
	require.ErrorContains(t, err, "disagrees")
}
