//go:build integration

package pq_test

import (
	"context"
	"encoding/json"
	"fmt"
	"net/url"
	"os"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/ClickHouse/ch-go"
	chproto "github.com/ClickHouse/ch-go/proto"
	"github.com/stretchr/testify/assert"
	"github.com/stretchr/testify/require"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
)

func dialClickHouse(t *testing.T) *ch.Client {
	t.Helper()

	dsn := os.Getenv("CLICKHOUSE_DSN")
	if dsn == "" {
		t.Skip("set CLICKHOUSE_DSN to a ClickHouse cluster with the xatu migrations, such as clickhouse://default:@127.0.0.1:9000/default from docker-compose")
	}

	u, err := url.Parse(dsn)
	require.NoError(t, err)

	password, _ := u.User.Password()

	client, err := ch.Dial(context.Background(), ch.Options{
		Address:  u.Host,
		Database: strings.TrimPrefix(u.Path, "/"),
		User:     u.User.Username(),
		Password: password,
	})
	require.NoError(t, err)

	t.Cleanup(func() { _ = client.Close() })

	return client
}

func exec(t *testing.T, client *ch.Client, query string) {
	t.Helper()

	var result chproto.Results

	require.NoError(t, client.Do(context.Background(), ch.Query{
		Body:     query,
		Result:   result.Auto(),
		OnResult: func(context.Context, chproto.Block) error { return nil },
	}), query)
}

func insert(t *testing.T, client *ch.Client, table string, batch route.ColumnarBatch) {
	t.Helper()

	input := batch.Input()
	require.NoError(t, client.Do(context.Background(), ch.Query{
		Body:     input.Into(table),
		Input:    input,
		Settings: []ch.Setting{ch.SettingInt("insert_distributed_sync", 1)},
	}))
}

func selectStrings(t *testing.T, client *ch.Client, query string) []string {
	t.Helper()

	var (
		col chproto.ColStr
		out []string
	)

	require.NoError(t, client.Do(context.Background(), ch.Query{
		Body: query,
		Settings: []ch.Setting{
			{Key: "output_format_json_quote_64bit_integers", Value: "1"},
			{Key: "date_time_output_format", Value: "unix_timestamp"},
		},
		Result: chproto.Results{{Name: "value", Data: &col}},
		OnResult: func(context.Context, chproto.Block) error {
			for i := 0; i < col.Rows(); i++ {
				out = append(out, col.Row(i))
			}

			return nil
		},
	}), query)

	return out
}

func columnTypes(t *testing.T, client *ch.Client, table string) map[string]string {
	t.Helper()

	types := map[string]string{}

	for _, line := range selectStrings(t, client, fmt.Sprintf("SELECT concat(name, '\\t', type) AS value FROM system.columns WHERE database = currentDatabase() AND table = '%s'", table)) {
		name, typ, _ := strings.Cut(line, "\t")
		types[name] = typ
	}

	return types
}

func unixToNs(t *testing.T, s string) string {
	t.Helper()

	sec, frac, _ := strings.Cut(s, ".")
	require.Len(t, frac, 9, "DateTime64(9) value %q", s)

	ns := strings.TrimLeft(sec+frac, "0")
	if ns == "" {
		ns = "0"
	}

	return ns
}

func normalizeClickHouse(t *testing.T, types map[string]string, raw string) row {
	t.Helper()

	var values map[string]any

	decoder := json.NewDecoder(strings.NewReader(raw))
	decoder.UseNumber()
	require.NoError(t, decoder.Decode(&values))

	var convert func(typ string, v any) any

	convert = func(typ string, v any) any {
		if v == nil {
			return nil
		}

		typ = strings.TrimSuffix(strings.TrimPrefix(typ, "Nullable("), ")")

		switch {
		case strings.HasPrefix(typ, "Array("):
			inner := strings.TrimSuffix(strings.TrimPrefix(typ, "Array("), ")")
			out := []any{}

			for _, e := range v.([]any) {
				out = append(out, convert(inner, e))
			}

			return out
		case typ == "UInt64":
			n, err := strconv.ParseUint(v.(string), 10, 64)
			require.NoError(t, err)

			return n
		case strings.HasPrefix(typ, "DateTime64(9"):
			return unixToNs(t, v.(string))
		default:
			return v
		}
	}

	r := row{}

	for col, v := range values {
		r[col] = convert(types[col], v)
	}

	return r
}

func TestIntegrationFixturesRoundTripThroughClickHouse(t *testing.T) {
	client := dialClickHouse(t)
	fixtures := append(append(append(loadFixtures(t), wire04Fixtures(t)...), wire04PresenceFixtures(t)...), wire05Fixtures(t)...)
	h := startReceiver(t)

	req, ordered := exportRequest(t, fixtures)
	_, err := h.exportGRPC(t, req)
	require.NoError(t, err)

	events := h.takeEvents()
	require.Len(t, events, len(ordered))

	types := map[string]map[string]string{}

	for i, f := range ordered {
		t.Run(f.name, func(t *testing.T) {
			event := events[i]
			network := fmt.Sprintf("pq-fixture-%d-%d", time.Now().UnixNano(), i)
			event.GetMeta().GetClient().GetEthereum().GetNetwork().Name = network

			r, batch := flatten(t, event)
			insert(t, client, r.TableName(), batch)

			if types[r.TableName()] == nil {
				types[r.TableName()] = columnTypes(t, client, r.TableName())
			}

			rows := selectStrings(t, client, fmt.Sprintf("SELECT formatRowNoNewline('JSONEachRow', *) AS value FROM %s FINAL WHERE meta_network_name = '%s'", r.TableName(), network))
			require.Len(t, rows, 1)

			got := rowToRecord(t, eventNameOf(r), normalizeClickHouse(t, types[r.TableName()], rows[0]))
			assert.Equal(t, canonicalJSON(t, f.record), canonicalJSON(t, got))
		})
	}
}

func TestIntegrationExportRetriesCollapse(t *testing.T) {
	retried := []fixture{loadFixtures(t)[2]}

	var raw []json.RawMessage

	readJSON(t, "testdata/examples-05.json", &raw)

	for _, f := range fixturesFromRaw(t, raw) {
		if name := f.record["event_name"]; name == processedEvent || name == publicationEvent {
			retried = append(retried, f)
		}
	}

	for _, f := range retried {
		t.Run(f.name, func(t *testing.T) { exportRetryCollapses(t, f) })
	}
}

func exportRetryCollapses(t *testing.T, f fixture) {
	t.Helper()

	client := dialClickHouse(t)
	h := startReceiver(t)
	req, ordered := exportRequest(t, []fixture{f})
	network := fmt.Sprintf("pq-retry-%d", time.Now().UnixNano())

	var (
		table string
		rt    route.Route
	)

	for attempt := range 2 {
		if attempt > 0 {
			time.Sleep(1100 * time.Millisecond)
		}

		_, err := h.exportGRPC(t, req)
		require.NoError(t, err)

		events := h.takeEvents()
		require.Len(t, events, 1)
		events[0].GetMeta().GetClient().GetEthereum().GetNetwork().Name = network

		var batch route.ColumnarBatch

		rt, batch = flatten(t, events[0])
		table = rt.TableName()
		insert(t, client, table, batch)
	}

	where := fmt.Sprintf("meta_network_name = '%s' AND process_id = '%s' AND event_seq = %s", network, ordered[0].record["process_id"], ordered[0].record["event_seq"])
	count := func(final string) string {
		return selectStrings(t, client, fmt.Sprintf("SELECT toString(count()) AS value FROM %s %s WHERE %s", table, final, where))[0]
	}

	assert.Equal(t, "1", count("FINAL"))

	rows := selectStrings(t, client, fmt.Sprintf("SELECT formatRowNoNewline('JSONEachRow', *) AS value FROM %s FINAL WHERE %s", table, where))
	require.Len(t, rows, 1)

	got := rowToRecord(t, eventNameOf(rt), normalizeClickHouse(t, columnTypes(t, client, table), rows[0]))
	assert.Equal(t, canonicalJSON(t, ordered[0].record), canonicalJSON(t, got))

	exec(t, client, fmt.Sprintf("OPTIMIZE TABLE %s_local ON CLUSTER '{cluster}' FINAL", table))
	assert.Equal(t, "1", count(""), "the two inserted rows merge into one")
}

// Exercise physical NULL vs epoch-zero vs nanosecond timestamps, rather than
// relying only on Go wrappers or nonzero example dates.
func wire04PresenceFixtures(t *testing.T) []fixture {
	t.Helper()

	var scheduled, completed fixture
	for _, f := range wire04Fixtures(t) {
		if f.record["event_name"] == "pq.duty_scheduled" {
			scheduled = f
		}
		if f.record["event_name"] == "pq.duty_completed" {
			completed = f
		}
	}

	var fixtures []fixture
	for _, value := range []string{"0", "1", "1800000000000000001"} {
		s := fixtureFromRecord(t, scheduled.record)
		recordData(t, s.record)["scheduled_publish_unix_ns"] = value
		fixtures = append(fixtures, fixtureFromRecord(t, s.record))

		c := fixtureFromRecord(t, completed.record)
		abandon(t, c.record, value)
		fixtures = append(fixtures, fixtureFromRecord(t, c.record))
	}

	return fixtures
}
