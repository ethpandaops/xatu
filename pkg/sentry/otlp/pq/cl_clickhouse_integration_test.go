//go:build integration

package pq_test

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
	"github.com/stretchr/testify/require"
)

func TestIntegrationCLStorage(t *testing.T) {
	client := dialClickHouse(t)
	fixtures := clFixtures(t)
	h := startReceiver(t)
	req, ordered := exportRequest(t, fixtures)
	response, err := h.exportGRPC(t, req)
	require.NoError(t, err)
	require.Nil(t, response.GetPartialSuccess())

	events := h.takeEvents()
	require.Len(t, events, len(ordered))

	for i, event := range events {
		t.Run(ordered[i].name, func(t *testing.T) {
			network := fmt.Sprintf("cl-fixture-%d-%d", time.Now().UnixNano(), i)
			event.GetMeta().GetClient().GetEthereum().GetNetwork().Name = network
			r, batch := flatten(t, event)
			insert(t, client, r.TableName(), batch)
			query := fmt.Sprintf("SELECT canonical_record_json AS value FROM %s WHERE meta_network_name = '%s'", r.TableName(), network)
			rows := selectStrings(t, client, query)
			require.Len(t, rows, 1)

			payload, _ := cl.Payload(event)
			require.Equal(t, payload.GetCanonicalRecordJson(), rows[0])
			ns := selectStrings(t, client, fmt.Sprintf("SELECT toString(toUnixTimestamp64Nano(event_date_time)) AS value FROM %s WHERE meta_network_name = '%s'", r.TableName(), network))
			require.Equal(t, []string{fmt.Sprint(ordered[i].record["timestamp_unix_ns"])}, ns)
			d, ok := ordered[i].record["data"].(map[string]any)
			require.True(t, ok)

			if obj, ok := d["object"].(map[string]any); ok && obj["builder_index"] != nil {
				index := selectStrings(t, client, fmt.Sprintf("SELECT ifNull(toString(builder_index), 'NULL') AS value FROM %s WHERE meta_network_name = '%s'", r.TableName(), network))
				require.Equal(t, []string{fmt.Sprint(obj["builder_index"])}, index)
			}

			if observed, ok := d["observed"].(map[string]any); ok {
				query := fmt.Sprintf("SELECT concat(toString(toUnixTimestamp64Nano(observed_date_time)), '/', toString(observed_mono_ns)) AS value FROM %s WHERE meta_network_name = '%s'", r.TableName(), network)
				require.Equal(t, []string{fmt.Sprint(observed["unix_ns"]) + "/" + fmt.Sprint(observed["mono_ns"])}, selectStrings(t, client, query))
				for _, ref := range []string{"related_receipt", "related_attempt"} {
					v, ok := d[ref].(map[string]any)
					require.True(t, ok)
					id, missing := "NULL", ""
					if v["id"] != nil {
						id = fmt.Sprint(v["id"])
					} else {
						missing = fmt.Sprint(v["missing"])
					}
					query := fmt.Sprintf("SELECT concat(ifNull(%s_id,'NULL'), '/', %s_missing) AS value FROM %s WHERE meta_network_name='%s'", ref, ref, r.TableName(), network)
					require.Equal(t, []string{id + "/" + missing}, selectStrings(t, client, query))
				}
			}
			for _, point := range []string{"handoff", "invoked", "returned", "received", "admitted", "decode_started", "decode_finished", "validation_started", "validation_finished", "terminal", "imported", "payload_available", "execution_validated"} {
				v, ok := d[point].(map[string]any)
				if !ok {
					ready, _ := d["readiness"].(map[string]any)
					v, ok = ready[point].(map[string]any)
				}

				if !ok {
					continue
				}

				utc, mono, missing := "NULL", "NULL", ""
				if ns, ok := v["unix_ns"].(string); ok {
					utc = ns
					mono = fmt.Sprint(v["mono_ns"])
				} else {
					missing = fmt.Sprint(v["missing"])
				}

				query := fmt.Sprintf("SELECT concat(ifNull(toString(toUnixTimestamp64Nano(%s_date_time)), 'NULL'), '/', ifNull(toString(%s_mono_ns), 'NULL'), '/', %s_missing) AS value FROM %s WHERE meta_network_name = '%s'", point, point, point, r.TableName(), network)
				require.Equal(t, []string{utc + "/" + mono + "/" + missing}, selectStrings(t, client, query))
			}
			// Exact retry may be deduplicated by replicated block deduplication; identity remains singular.
			insert(t, client, r.TableName(), batch)
			counts := selectStrings(t, client, fmt.Sprintf("SELECT toString(uniqExact(payload_hash)) AS value FROM %s WHERE meta_network_name = '%s'", r.TableName(), network))
			require.Equal(t, []string{"1"}, counts)
			// Exact nanosecond predicates keep boundaries below microsecond precision.
			n, parseErr := strconv.ParseInt(fmt.Sprint(ordered[i].record["timestamp_unix_ns"]), 10, 64)
			require.NoError(t, parseErr)
			exact := selectStrings(t, client, fmt.Sprintf("SELECT toString(count()) AS value FROM %s WHERE meta_network_name = '%s' AND event_date_time > fromUnixTimestamp64Nano(%d) AND event_date_time < fromUnixTimestamp64Nano(%d)", r.TableName(), network, n-1, n+1))
			require.Len(t, exact, 1)
			require.Contains(t, []string{"1", "2"}, exact[0])
		})
	}
	// A changed event under the same process/sequence is preserved for conflict detection.
	event := events[0]
	payload, _ := cl.Payload(event)

	var record map[string]any
	require.NoError(t, json.Unmarshal([]byte(payload.GetCanonicalRecordJson()), &record))
	data, ok := record["data"].(map[string]any)
	require.True(t, ok)

	data["protocol_variant"] = "conflicting-variant"
	raw, err := json.Marshal(record)
	require.NoError(t, err)

	payload.CanonicalRecordJson = string(raw)
	r, batch := flatten(t, event)
	insert(t, client, r.TableName(), batch)

	network := event.GetMeta().GetClient().GetEthereum().GetNetwork().GetName()
	counts := selectStrings(t, client, fmt.Sprintf("SELECT toString(uniqExact(payload_hash)) AS value FROM %s WHERE meta_network_name = '%s'", r.TableName(), network))
	require.Equal(t, []string{"2"}, counts)
}

func TestIntegrationCLLifecycleJoins(t *testing.T) {
	client := dialClickHouse(t)
	h := startReceiver(t)
	// Published spec examples contain two source processes and both object kinds.
	req, _ := exportRequest(t, clFixtures(t)[:8])
	response, err := h.exportGRPC(t, req)
	require.NoError(t, err)
	require.Nil(t, response.GetPartialSuccess())

	events := h.takeEvents()
	require.Len(t, events, 8)

	network := fmt.Sprintf("cl-joins-%d", time.Now().UnixNano())
	for _, event := range events {
		event.GetMeta().GetClient().GetEthereum().GetNetwork().Name = network
		r, batch := flatten(t, event)
		insert(t, client, r.TableName(), batch)
	}

	q := fmt.Sprintf(`WITH contexts AS (SELECT DISTINCT process_id, context_id FROM otel_cl_context WHERE meta_network_name='%s'),
 receipts AS (SELECT DISTINCT process_id,receipt_id FROM otel_cl_object_received WHERE meta_network_name='%s')
 SELECT concat(toString(count()),'/',toString(countIf(isNull(c.context_id))),'/',toString(countIf(isNull(r.receipt_id)))) AS value
 FROM otel_cl_object_processed p LEFT JOIN contexts c ON p.process_id=c.process_id AND p.context_id=c.context_id
 LEFT JOIN receipts r ON p.process_id=r.process_id AND p.receipt_id=r.receipt_id
 WHERE p.meta_network_name='%s' SETTINGS join_use_nulls=1`, network, network, network)
	require.Equal(t, []string{"2/0/0"}, selectStrings(t, client, q))
	// This only establishes a fixture join, not live origin or clock accuracy.
	q = fmt.Sprintf(`SELECT toString(count()) AS value FROM otel_cl_object_published p
 INNER JOIN otel_cl_object_received r ON p.message_topic=r.message_topic AND p.message_gossip_id=r.message_gossip_id AND p.object_kind=r.object_kind
 WHERE p.meta_network_name='%s' AND r.meta_network_name='%s' AND p.process_id != r.process_id`, network, network)
	require.Equal(t, []string{"2"}, selectStrings(t, client, q))
}

func TestIntegrationCLNativeStageJoins(t *testing.T) {
	client := dialClickHouse(t)
	h := startReceiver(t)
	fixtures := []fixture{}
	for _, f := range clFixtures(t) {
		if strings.HasPrefix(f.name, "readiness.json/") {
			fixtures = append(fixtures, f)
		}
	}
	require.Len(t, fixtures, 14)
	// Reverse delivery exercises stage admission before its context and parents.
	for i, j := 0, len(fixtures)-1; i < j; i, j = i+1, j-1 {
		fixtures[i], fixtures[j] = fixtures[j], fixtures[i]
	}
	request, _ := exportRequest(t, fixtures)
	code, response := h.exportHTTP(t, request)
	require.Equal(t, 200, code)
	require.Nil(t, response.GetPartialSuccess())
	network := fmt.Sprintf("cl-native-joins-%d", time.Now().UnixNano())
	for _, event := range h.takeEvents() {
		event.GetMeta().GetClient().GetEthereum().GetNetwork().Name = network
		r, batch := flatten(t, event)
		insert(t, client, r.TableName(), batch)
	}
	query := fmt.Sprintf(`WITH contexts AS (SELECT DISTINCT process_id,context_id FROM otel_cl_context WHERE meta_network_name='%s'),
 attempts AS (SELECT DISTINCT process_id,attempt_id,terminal_mono_ns FROM otel_cl_object_processed WHERE meta_network_name='%s')
 SELECT concat(toString(count()),'/',toString(countIf(isNull(c.context_id))), '/',toString(countIf(isNull(s.related_attempt_id))), '/',toString(countIf(isNotNull(s.related_attempt_id) AND isNull(p.attempt_id))), '/',toString(countIf(s.observed_mono_ns > p.terminal_mono_ns + 24000000000))) AS value
 FROM otel_cl_object_stage s LEFT JOIN contexts c ON s.process_id=c.process_id AND s.context_id=c.context_id
 LEFT JOIN attempts p ON s.process_id=p.process_id AND s.related_attempt_id=p.attempt_id
 WHERE s.meta_network_name='%s' SETTINGS join_use_nulls=1`, network, network, network)
	require.Equal(t, []string{"6/0/1/0/1"}, selectStrings(t, client, query))
	query = fmt.Sprintf("SELECT arrayStringConcat(arraySort(groupArray(outcome)),',') AS value FROM otel_cl_object_stage WHERE meta_network_name='%s' AND stage='execution'", network)
	require.Equal(t, []string{"error,syncing,valid"}, selectStrings(t, client, query))
}
