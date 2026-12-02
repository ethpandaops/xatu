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
	fixtures := append(load(t, "brakebear-capture.json"), load(t, "infra.queue.examples.json")...)

	fixtures = append(fixtures, readbackContext(t))
	for _, f := range fixtures {
		event, err := converted(record(f))
		require.NoError(t, err)

		var selected route.Route

		for _, r := range all {
			for _, n := range r.EventNames() {
				if n == event.GetEvent().GetName() {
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

		var (
			count chproto.ColUInt64
			wall  chproto.ColInt64
		)
		require.NoError(t, client.Do(ctx, ch.Query{Body: "SELECT count(), min(toUnixTimestamp64Nano(event_date_time)) FROM " + table + " FINAL WHERE process_id = {process:String} AND event_seq = {seq:UInt64}", Parameters: ch.Parameters(map[string]any{"process": Text(f, "process_id"), "seq": strconv.FormatUint(Num(f, "event_seq"), 10)}), Result: chproto.Results{{Name: "count()", Data: &count}, {Name: "min(toUnixTimestamp64Nano(event_date_time))", Data: &wall}}}))
		require.Equal(t, uint64(1), count.Row(0))
		require.Equal(t, int64(Num(f, "timestamp_unix_ns")), wall.Row(0))

		if p := event.GetOtelInfraNetworkContext(); p != nil {
			names := new(chproto.ColStr).Array()
			values := new(chproto.ColUInt64).Array()
			require.NoError(t, client.Do(ctx, ch.Query{Body: "SELECT sources_config_parameters_name, sources_config_parameters_value FROM " + table + " FINAL WHERE process_id = {process:String} AND event_seq = {seq:UInt64}", Parameters: ch.Parameters(map[string]any{"process": Text(f, "process_id"), "seq": strconv.FormatUint(Num(f, "event_seq"), 10)}), Result: chproto.Results{{Name: "sources_config_parameters_name", Data: names}, {Name: "sources_config_parameters_value", Data: values}}}))
			require.Equal(t, p.GetSourcesConfigParametersName(), names.Row(0))
			require.Equal(t, p.GetSourcesConfigParametersValue(), values.Row(0))
		}

		if p := event.GetOtelInfraNetworkSamples(); p != nil {
			values := chproto.NewArray[chproto.Nullable[uint64]](new(chproto.ColUInt64).Nullable())

			var anchor chproto.ColUInt64
			require.NoError(t, client.Do(ctx, ch.Query{Body: "SELECT observations_values, anchor_unix_ns FROM " + table + " FINAL WHERE process_id = {process:String} AND event_seq = {seq:UInt64}", Parameters: ch.Parameters(map[string]any{"process": Text(f, "process_id"), "seq": strconv.FormatUint(Num(f, "event_seq"), 10)}), Result: chproto.Results{{Name: "observations_values", Data: values}, {Name: "anchor_unix_ns", Data: &anchor}}}))
			require.Equal(t, p.GetAnchorUnixNs(), anchor.Row(0))
			got := values.Row(0)
			require.Len(t, got, len(p.GetObservationsValues()))

			for i, n := range p.GetObservationsValues() {
				require.Equal(t, p.GetObservationsValuesMissing()[i] == "", got[i].Set)

				if got[i].Set {
					require.Equal(t, n, got[i].Value)
				}
			}
		}
	}
}
