package pq_test

import (
	"bytes"
	"encoding/json"
	"net/http"
	"testing"

	"github.com/stretchr/testify/require"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/pq"
)

type namedRecord struct {
	Name    string            `json:"name"`
	Record  map[string]any    `json:"record"`
	Records []json.RawMessage `json:"records"`
}

//nolint:tagliatelle // field names of the external fixture
type wire05Conformance struct {
	Valid          []namedRecord `json:"valid"`
	Invalid        []namedRecord `json:"invalid"`
	ValidSequences []struct {
		Records []json.RawMessage `json:"records"`
	} `json:"valid_sequences"`
	InvalidSequences []struct {
		Records []json.RawMessage `json:"records"`
	} `json:"invalid_sequences"`
}

func fixturesFromRaw(t *testing.T, raw []json.RawMessage) []fixture {
	t.Helper()

	fixtures := make([]fixture, 0, len(raw))
	for _, data := range raw {
		var record map[string]any

		dec := json.NewDecoder(bytes.NewReader(data))
		dec.UseNumber()
		require.NoError(t, dec.Decode(&record))
		fixtures = append(fixtures, fixtureFromRecord(t, record))
	}

	return fixtures
}

func wire05Conformances(t *testing.T) []wire05Conformance {
	t.Helper()

	files := []string{"testdata/conformance-shapes-05.json", "testdata/conformance-metadata-05.json", "testdata/conformance-duty-05.json"}
	out := make([]wire05Conformance, len(files))

	for i, file := range files {
		readJSON(t, file, &out[i])
	}

	return out
}

func wire05Fixtures(t *testing.T) []fixture {
	t.Helper()

	var raw []json.RawMessage

	readJSON(t, "testdata/examples-05.json", &raw)

	for _, c := range wire05Conformances(t) {
		for _, v := range c.Valid {
			if v.Record == nil {
				raw = append(raw, v.Records...)

				continue
			}

			b, err := json.Marshal(v.Record)
			require.NoError(t, err)

			raw = append(raw, b)
		}

		for _, s := range c.ValidSequences {
			raw = append(raw, s.Records...)
		}

		for _, s := range c.InvalidSequences {
			raw = append(raw, s.Records...)
		}
	}

	return fixturesFromRaw(t, raw)
}

func TestWire05RoundTripAlongside03And04(t *testing.T) {
	h := startReceiver(t)
	fixtures := append(append(loadFixtures(t), wire04Fixtures(t)...), wire05Fixtures(t)...)

	req, ordered := exportRequest(t, fixtures)

	code, resp := h.exportHTTP(t, req)
	require.Equal(t, http.StatusOK, code)
	require.Nil(t, resp.GetPartialSuccess())

	events := h.takeEvents()
	require.Len(t, events, len(ordered))

	versions := map[string]int{}

	for i, event := range events {
		r, b := flatten(t, event)
		got := rowToRecord(t, eventNameOf(r), normalizeSnapshot(t, snapshotRow(t, b)))
		require.Equal(t, canonicalJSON(t, ordered[i].record), canonicalJSON(t, got), ordered[i].name)

		versions[ordered[i].str(t, "schema_version")]++
	}

	require.Positive(t, versions[pq.SchemaVersion05])
	require.Positive(t, versions[pq.SchemaVersion04])
	require.Positive(t, versions[pq.SchemaVersion])
}

func TestWire05InvalidFixturesAreRejected(t *testing.T) {
	for _, c := range wire05Conformances(t) {
		for _, invalid := range c.Invalid {
			if invalid.Record["schema_version"] != pq.SchemaVersion05 {
				continue
			}

			t.Run(invalid.Name, func(t *testing.T) {
				h := startReceiver(t)
				req, _ := exportRequest(t, []fixture{fixtureFromRecord(t, invalid.Record)})
				resp, err := h.exportGRPC(t, req)
				require.NoError(t, err)
				require.EqualValues(t, 1, resp.GetPartialSuccess().GetRejectedLogRecords(), acceptedValue)
				require.Empty(t, h.takeEvents())
			})
		}
	}
}

func TestWire05PublicationIsNotAcceptedUnderOldNames(t *testing.T) {
	var publication map[string]any

	for _, f := range wire05Fixtures(t) {
		if f.record["event_name"] == publicationEvent {
			publication = f.record

			break
		}
	}

	require.NotNil(t, publication)

	for _, mutate := range []func(map[string]any){
		func(r map[string]any) { r["event_name"] = "pq.aggregate_published" },
		func(r map[string]any) { r["schema_version"] = pq.SchemaVersion04 },
	} {
		f := fixtureFromRecord(t, publication)
		mutate(f.record)

		h := startReceiver(t)
		req, _ := exportRequest(t, []fixture{fixtureFromRecord(t, f.record)})
		resp, err := h.exportGRPC(t, req)
		require.NoError(t, err)
		require.Nil(t, resp.GetPartialSuccess())
		require.Empty(t, h.takeEvents())
	}
}

func TestWire05SummaryRules(t *testing.T) {
	var processed, publication fixture

	for _, f := range wire05Fixtures(t) {
		d := recordData(t, f.record)

		if f.record["event_name"] == processedEvent && d[outcomeKey] == acceptedValue && processed.record == nil {
			processed = f
		}

		if f.record["event_name"] == publicationEvent && publication.record == nil {
			publication = f
		}
	}

	require.NotNil(t, processed.record)
	require.NotNil(t, publication.record)

	notExposed := map[string]any{missingField: notExposedValue}
	notReached := map[string]any{missingField: "not_reached"}
	closed := func(r map[string]any) map[string]any {
		c, ok := recordData(t, r)["closed"].(map[string]any)
		require.True(t, ok)

		return c
	}

	cases := []struct {
		name   string
		base   fixture
		change func(map[string]any)
		valid  bool
	}{
		{"receipt identity unavailable", processed, func(r map[string]any) { recordData(t, r)["receipt_attempt"] = notExposed }, true},
		{"pending pool at expiry", processed, func(r map[string]any) {
			recordData(t, r)["pool_outcome"] = "pending"
			recordData(t, r)["usable"] = notReached
			closed(r)["cause"] = "expired"
		}, true},
		{"pending pool resolved", processed, func(r map[string]any) {
			recordData(t, r)["pool_outcome"] = "pending"
			recordData(t, r)["usable"] = notReached
		}, false},
		{"close is not the record time", processed, func(r map[string]any) { r["timestamp_unix_ns"] = "1800000000000000001" }, false},
		{"close of another process", processed, func(r map[string]any) {
			at, _ := closed(r)[atKey].(map[string]any)
			at["process_id"] = "99999999-9999-4999-8999-999999999999"
		}, false},
		{"refused submission accepted", processed, func(r map[string]any) {
			recordData(t, r)["admission"] = map[string]any{outcomeKey: rejectedValue, atKey: notExposed, reasonKey: "queue_full"}
		}, false},
		{"stage without a decision", processed, func(r map[string]any) { recordData(t, r)[outcomeKey] = unknownValue }, false},
		{"inserted without usable", processed, func(r map[string]any) { recordData(t, r)["usable"] = notReached }, false},
		{"pool reason on inserted", processed, func(r map[string]any) { recordData(t, r)["pool_reason"] = "pool_error" }, false},
		{"old validation outcome", processed, func(r map[string]any) { recordData(t, r)["validation_outcome"] = acceptedValue }, false},
		{"old queued point", processed, func(r map[string]any) {
			d := recordData(t, r)
			d["queued"] = d["submitted"]
			delete(d, "submitted")
		}, false},
		{"processed under 0.4", processed, func(r map[string]any) { r["schema_version"] = pq.SchemaVersion04 }, false},
		{"local result after invocation", publication, func(r map[string]any) {
			recordData(t, r)["result"] = map[string]any{outcomeKey: "failed", "stage": "local", atKey: notExposed, reasonKey: "queue_full"}
		}, false},
		{"result unknown at expiry", publication, func(r map[string]any) {
			recordData(t, r)["result"] = map[string]any{outcomeKey: unknownValue}
			closed(r)["cause"] = "expired"
		}, true},
		{"result unknown resolved", publication, func(r map[string]any) {
			recordData(t, r)["result"] = map[string]any{outcomeKey: unknownValue}
		}, false},
		{"accepted without gossip ID", publication, func(r map[string]any) {
			recordData(t, r)["message"] = map[string]any{topicKey: "t", missingField: "not_created"}
		}, false},
		{"old requested point", publication, func(r map[string]any) {
			d := recordData(t, r)
			d["requested"] = d["invoked"]
		}, false},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := fixtureFromRecord(t, tc.base.record)
			tc.change(f.record)
			f = fixtureFromRecord(t, f.record)
			h := startReceiver(t)
			req, _ := exportRequest(t, []fixture{f})
			resp, err := h.exportGRPC(t, req)
			require.NoError(t, err)

			if !tc.valid {
				require.EqualValues(t, 1, resp.GetPartialSuccess().GetRejectedLogRecords())
				require.Empty(t, h.takeEvents())

				return
			}

			require.Nil(t, resp.GetPartialSuccess())

			events := h.takeEvents()
			require.Len(t, events, 1)
			r, b := flatten(t, events[0])
			got := rowToRecord(t, eventNameOf(r), normalizeSnapshot(t, snapshotRow(t, b)))
			require.Equal(t, canonicalJSON(t, f.record), canonicalJSON(t, got))
		})
	}
}
