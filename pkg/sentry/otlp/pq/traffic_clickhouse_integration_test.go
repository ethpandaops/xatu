//go:build integration

package pq_test

import (
	"fmt"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/ethpandaops/xatu/pkg/sentry/otlp/traffic"
	"github.com/stretchr/testify/require"
)

func TestIntegrationTrafficStorage(t *testing.T) {
	client := dialClickHouse(t)
	h := startReceiver(t)
	req, fixtures := exportRequest(t, trafficFixtures(t))
	response, err := h.exportGRPC(t, req)
	require.NoError(t, err)
	require.Zero(t, response.GetPartialSuccess().GetRejectedLogRecords())
	events := h.takeEvents()
	require.Len(t, events, len(fixtures))
	for i, event := range events {
		t.Run(fixtures[i].name, func(t *testing.T) {
			if _, name := traffic.Payload(event); name == "" {
				return
			}
			network := fmt.Sprintf("traffic-test-%d-%d", time.Now().UnixNano(), i)
			event.Meta.Client.Ethereum.Network.Name = network
			r, batch := flatten(t, event)
			insert(t, client, r.TableName(), batch)
			p, name := traffic.Payload(event)
			query := func(expr string) []string {
				return selectStrings(t, client, fmt.Sprintf("SELECT %s AS value FROM %s WHERE meta_network_name='%s'", expr, r.TableName(), network))
			}
			require.Equal(t, []string{p.GetCanonicalRecordJson()}, query("canonical_record_json"))
			require.Equal(t, []string{fixtures[i].str(t, "timestamp_unix_ns")}, query("toString(toUnixTimestamp64Nano(event_date_time))"))
			require.Equal(t, []string{p.GetHostId()}, query("source_host_id"))
			require.Equal(t, []string{p.GetSourceResourceJson()}, query("source_resource_json"))
			d := traffic.Obj(fixtures[i].record, "data")
			switch name {
			case traffic.BandwidthSamples:
				var values, units, missing string
				add := func(s *string, v string) {
					if *s != "" {
						*s += "/"
					}
					*s += v
				}
				for _, s := range traffic.List(d, "series") {
					for _, bucket := range traffic.List(traffic.Map(s), "buckets") {
						for _, dir := range []string{"rx", "tx"} {
							v := traffic.Obj(traffic.Map(bucket), dir)
							if reason := traffic.Text(v, "missing"); reason != "" {
								add(&values, "NULL")
								add(&units, "NULL")
								add(&missing, reason)
							} else {
								add(&values, traffic.Text(v, "payload_bytes"))
								add(&units, traffic.Text(v, "units"))
								add(&missing, "observed")
							}
						}
					}
				}
				require.Equal(t, []string{values}, query("arrayStringConcat(arrayMap(x -> ifNull(toString(x),'NULL'), payload_bytes),'/')"))
				require.Equal(t, []string{units}, query("arrayStringConcat(arrayMap(x -> ifNull(toString(x),'NULL'), units),'/')"))
				require.Equal(t, []string{missing}, query("arrayStringConcat(arrayMap(x -> if(x='','observed',x), missing_reasons),'/')"))
			case traffic.InfraSamples:
				var want string
				for _, o := range traffic.List(d, "observations") {
					for _, v := range traffic.List(traffic.Map(o), "values") {
						if want != "" {
							want += "/"
						}
						if n, ok := v.(string); ok {
							want += n
						} else {
							want += "NULL"
						}
					}
				}
				require.Equal(t, []string{want}, query("arrayStringConcat(arrayMap(x -> ifNull(toString(x),'NULL'), metric_values),'/')"))
				require.Equal(t, []string{traffic.Text(traffic.Obj(d, "anchor"), "unix_ns")}, query("toString(anchor_unix_ns)"))
			}
			ns, err := strconv.ParseInt(fixtures[i].str(t, "timestamp_unix_ns"), 10, 64)
			require.NoError(t, err)
			exact := selectStrings(t, client, fmt.Sprintf("SELECT toString(count()) AS value FROM %s WHERE meta_network_name='%s' AND event_date_time>fromUnixTimestamp64Nano(%d) AND event_date_time<fromUnixTimestamp64Nano(%d)", r.TableName(), network, ns-1, ns+1))
			require.Equal(t, []string{"1"}, exact)
		})
	}
}

func TestIntegrationTrafficContextJoins(t *testing.T) {
	client := dialClickHouse(t)
	h := startReceiver(t)
	var selected []fixture
	for _, f := range trafficFixtures(t) {
		if strings.HasPrefix(f.name, "lighthouse-mirror.json/") || strings.HasPrefix(f.name, "brakebear-capture.json/") {
			selected = append(selected, f)
		}
	}
	req, _ := exportRequest(t, selected)
	response, err := h.exportGRPC(t, req)
	require.NoError(t, err)
	require.Zero(t, response.GetPartialSuccess().GetRejectedLogRecords())
	network := fmt.Sprintf("traffic-join-%d", time.Now().UnixNano())
	var legacy []map[string]any
	for i, event := range h.takeEvents() {
		if _, name := traffic.Payload(event); name == "" {
			legacy = append(legacy, selected[i].record)
			continue
		}
		event.Meta.Client.Ethereum.Network.Name = network
		r, batch := flatten(t, event)
		insert(t, client, r.TableName(), batch)
	}
	var stored []map[string]any
	for _, table := range []string{"otel_cl_traffic_context", "otel_cl_traffic", "otel_infra_network_context", "otel_infra_network_samples"} {
		values := selectStrings(t, client, fmt.Sprintf("SELECT canonical_record_json AS value FROM %s WHERE meta_network_name='%s'", table, network))
		require.NotEmpty(t, values)
		for _, value := range values {
			record, err := traffic.DecodeJSON([]byte(value))
			require.NoError(t, err)
			stored = append(stored, record)
		}
	}
	coverage, err := traffic.Reconcile(stored)
	require.NoError(t, err)
	require.Zero(t, coverage.UnresolvedContexts)
	require.Zero(t, coverage.MissingFragments)
	rows, err := traffic.CanonicalAggregates(append(stored, legacy...))
	require.NoError(t, err)
	require.Len(t, rows, 40)
	for _, row := range rows {
		require.Equal(t, "bandwidth", row.Source)
	}
	for _, tables := range [][2]string{{"otel_cl_traffic", "otel_cl_traffic_context"}, {"otel_infra_network_samples", "otel_infra_network_context"}} {
		query := fmt.Sprintf("SELECT toString(count()) AS value FROM %s AS s LEFT JOIN %s AS c ON s.process_id=c.process_id AND s.context_id=c.context_id AND s.meta_network_name=c.meta_network_name WHERE s.meta_network_name='%s' AND c.process_id=''", tables[0], tables[1], network)
		require.Equal(t, []string{"0"}, selectStrings(t, client, query))
	}
}
