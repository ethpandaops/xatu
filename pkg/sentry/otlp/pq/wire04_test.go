package pq_test

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math"
	"net/http"
	"strconv"
	"testing"

	"github.com/stretchr/testify/require"
)

const (
	wire04GRPC = "grpc"
	wire04HTTP = "http"
)

func fixtureFromRecord(t *testing.T, record map[string]any) fixture {
	t.Helper()

	raw, err := json.Marshal(record)
	require.NoError(t, err)

	var clone map[string]any

	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.UseNumber()
	require.NoError(t, dec.Decode(&clone))
	data, err := json.Marshal(clone["data"])
	require.NoError(t, err)

	members, ok := orderedJSON(t, data).([]member)
	require.True(t, ok)

	return fixture{name: fmt.Sprint(clone["event_name"]), raw: raw, record: clone, data: members}
}

func wire04Fixtures(t *testing.T) []fixture {
	t.Helper()

	var raw []json.RawMessage

	for _, file := range []string{"testdata/examples-04.json", "testdata/lighthouse-04.json"} {
		var records []json.RawMessage
		readJSON(t, file, &records)
		raw = append(raw, records...)
	}

	var conformance struct {
		Valid []struct {
			Records []json.RawMessage `json:"records"`
		} `json:"valid"`
	}
	readJSON(t, "testdata/conformance-duty-04.json", &conformance)

	for _, c := range conformance.Valid {
		raw = append(raw, c.Records...)
	}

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

func TestWire04RoundTripAlongside03(t *testing.T) {
	h := startReceiver(t)
	fixtures := append(loadFixtures(t), wire04Fixtures(t)...)

	req, ordered := exportRequest(t, fixtures)
	for _, transport := range []string{wire04GRPC, wire04HTTP} {
		t.Run(transport, func(t *testing.T) {
			if transport == wire04GRPC {
				resp, err := h.exportGRPC(t, req)
				require.NoError(t, err)
				require.Nil(t, resp.GetPartialSuccess())
			} else {
				code, resp := h.exportHTTP(t, req)
				require.Equal(t, http.StatusOK, code)
				require.Nil(t, resp.GetPartialSuccess())
			}

			events := h.takeEvents()
			require.Len(t, events, len(ordered))

			for i, event := range events {
				r, b := flatten(t, event)
				got := rowToRecord(t, eventNameOf(r), normalizeSnapshot(t, snapshotRow(t, b)))
				require.Equal(t, canonicalJSON(t, ordered[i].record), canonicalJSON(t, got), ordered[i].name)
			}
		})
	}
}

func TestWire04DutyRules(t *testing.T) {
	var scheduled, completed fixture

	for _, f := range wire04Fixtures(t) {
		if f.record["event_name"] == "pq.duty_scheduled" {
			scheduled = f
		}

		if f.record["event_name"] == "pq.duty_completed" && recordData(t, f.record)["outcome"] == "published" {
			completed = f
		}
	}

	require.NotNil(t, scheduled.record)
	require.NotNil(t, completed.record)

	cases := []struct {
		name   string
		base   fixture
		change func(map[string]any)
		valid  bool
	}{
		{"target zero", scheduled, func(r map[string]any) { recordData(t, r)["scheduled_publish_unix_ns"] = "0" }, true},
		{"target exact ns", scheduled, func(r map[string]any) {
			recordData(t, r)["scheduled_publish_unix_ns"] = "1700000000000000001"
		}, true},
		{"target absent", scheduled, func(r map[string]any) { delete(recordData(t, r), "scheduled_publish_unix_ns") }, false},
		{"old proposal field", scheduled, func(r map[string]any) { recordData(t, r)["proposal_unix_ns"] = "0" }, false},
		{"old broadcast field", scheduled, func(r map[string]any) { recordData(t, r)["broadcast_unix_ns"] = "0" }, false},
		{"04 target under 03", scheduled, func(r map[string]any) { r["schema_version"] = "eth.telemetry/0.3" }, false},
		{"late forbidden", completed, func(r map[string]any) { recordData(t, r)["late"] = false }, false},
		{"deadline wrong outcome", completed, func(r map[string]any) { recordData(t, r)["deadline_unix_ns"] = "0" }, false},
		{"abandoned cutoff", completed, func(r map[string]any) { abandon(t, r, "1700000000000000001") }, true},
		{"abandoned zero cutoff", completed, func(r map[string]any) { abandon(t, r, "0") }, true},
		{"abandoned missing cutoff", completed, func(r map[string]any) { abandon(t, r, "0"); delete(recordData(t, r), "deadline_unix_ns") }, false},
		{"abandoned wrong reason", completed, func(r map[string]any) { abandon(t, r, "0"); recordData(t, r)["reason"] = "other" }, false},
		{"abandoned published", completed, func(r map[string]any) {
			abandon(t, r, "0")
			recordData(t, r)["published_at"] = recordData(t, r)["terminal"]
		}, false},
		{"cutoff beyond storage range", completed, func(r map[string]any) { abandon(t, r, strconv.FormatUint(math.MaxUint64, 10)) }, false},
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

			if tc.valid {
				require.Nil(t, resp.GetPartialSuccess())

				events := h.takeEvents()
				require.Len(t, events, 1)
				r, b := flatten(t, events[0])
				got := rowToRecord(t, eventNameOf(r), normalizeSnapshot(t, snapshotRow(t, b)))
				require.Equal(t, canonicalJSON(t, f.record), canonicalJSON(t, got))
			} else {
				require.EqualValues(t, 1, resp.GetPartialSuccess().GetRejectedLogRecords())
				require.Empty(t, h.takeEvents())
			}
		})
	}
}

func abandon(t *testing.T, r map[string]any, deadline string) {
	t.Helper()

	d := recordData(t, r)
	d["outcome"] = "missed_deadline"
	d["reason"] = "deadline"
	d["deadline_unix_ns"] = deadline
	delete(d, "published_at")
	delete(d, "publication")
}

func TestPublishedWire04NegativeDutyFixtures(t *testing.T) {
	var fixtures struct {
		Invalid []struct {
			Name   string         `json:"name"`
			Record map[string]any `json:"record"`
		} `json:"invalid"`
	}
	readJSON(t, "testdata/conformance-duty-04.json", &fixtures)

	for _, f := range fixtures.Invalid {
		// This fixture intentionally uses the historical envelope and is valid
		// under our dual-version receiver. It is not relabeled as 0.4.
		if f.Record["schema_version"] != "eth.telemetry/0.4" {
			continue
		}

		t.Run(f.Name, func(t *testing.T) {
			h := startReceiver(t)
			req, _ := exportRequest(t, []fixture{fixtureFromRecord(t, f.Record)})
			resp, err := h.exportGRPC(t, req)
			require.NoError(t, err)
			require.EqualValues(t, 1, resp.GetPartialSuccess().GetRejectedLogRecords())
			require.Empty(t, h.takeEvents())
		})
	}
}

func recordData(t *testing.T, r map[string]any) map[string]any {
	t.Helper()

	d, ok := r["data"].(map[string]any)
	require.True(t, ok)

	return d
}
