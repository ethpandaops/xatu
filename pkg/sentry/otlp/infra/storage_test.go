package infra

import (
	"context"
	"os"
	"strconv"
	"testing"
	"time"

	"github.com/ClickHouse/ch-go"
	chproto "github.com/ClickHouse/ch-go/proto"
	"github.com/stretchr/testify/require"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	routes "github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
)

// Uses an already migrated disposable database. Opt-in to avoid touching any
// developer or production table in ordinary unit test runs.
func TestClickHouseBrakebearRoundTrip(t *testing.T) {
	addr := os.Getenv("XATU_INFRA_TEST_CLICKHOUSE")
	if addr == "" {
		t.Skip("set XATU_INFRA_TEST_CLICKHOUSE to a migrated disposable server")
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
	defer cancel()
	client, err := ch.Dial(ctx, ch.Options{Address: addr})
	require.NoError(t, err)
	defer client.Close()
	all, err := routes.All()
	require.NoError(t, err)
	for _, file := range []string{"brakebear-capture.json", "infra.queue.examples.json"} {
		for _, f := range load(t, file) {
			event, err := converted(record(f))
			require.NoError(t, err)
			var selected route.Route
			for _, r := range all {
				for _, n := range r.EventNames() {
					if n == event.Event.Name {
						selected = r
					}
				}
			}
			require.NotNil(t, selected)
			batch := selected.NewBatch()
			require.NoError(t, batch.FlattenTo(event))
			input := batch.Input()
			table := selected.TableName() + "_local"
			// Insert the same event twice. FINAL must collapse retries to one identity.
			for range 2 {
				require.NoError(t, client.Do(ctx, ch.Query{Body: input.Into(table), Input: input}))
			}
			var count chproto.ColUInt64
			var wall chproto.ColInt64
			require.NoError(t, client.Do(ctx, ch.Query{Body: "SELECT count(), min(toUnixTimestamp64Nano(event_date_time)) FROM " + table + " FINAL WHERE process_id = {process:String} AND event_seq = {seq:UInt64}", Parameters: ch.Parameters(map[string]any{"process": Text(f, "process_id"), "seq": strconv.FormatUint(Num(f, "event_seq"), 10)}), Result: chproto.Results{{Name: "count()", Data: &count}, {Name: "min(toUnixTimestamp64Nano(event_date_time))", Data: &wall}}}))
			require.Equal(t, uint64(1), count.Row(0))
			require.Equal(t, int64(Num(f, "timestamp_unix_ns")), wall.Row(0))
			if p := event.GetOtelInfraNetworkSamples(); p != nil {
				values := chproto.NewArray[chproto.Nullable[uint64]](new(chproto.ColUInt64).Nullable())
				var anchor chproto.ColUInt64
				require.NoError(t, client.Do(ctx, ch.Query{Body: "SELECT observations_values, anchor_unix_ns FROM " + table + " FINAL WHERE process_id = {process:String} AND event_seq = {seq:UInt64}", Parameters: ch.Parameters(map[string]any{"process": Text(f, "process_id"), "seq": strconv.FormatUint(Num(f, "event_seq"), 10)}), Result: chproto.Results{{Name: "observations_values", Data: values}, {Name: "anchor_unix_ns", Data: &anchor}}}))
				require.Equal(t, p.AnchorUnixNs, anchor.Row(0))
				got := values.Row(0)
				require.Len(t, got, len(p.ObservationsValues))
				for i, n := range p.ObservationsValues {
					require.Equal(t, p.ObservationsValuesMissing[i] == "", got[i].Set)
					if got[i].Set {
						require.Equal(t, n, got[i].Value)
					}
				}
			}
		}
	}
}
