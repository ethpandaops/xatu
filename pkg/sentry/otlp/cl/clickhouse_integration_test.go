//go:build integration

package cl_test

import (
	stdcontext "context"
	"encoding/json"
	"fmt"
	"net/url"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/ClickHouse/ch-go"
	chproto "github.com/ClickHouse/ch-go/proto"
	"github.com/stretchr/testify/require"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	tabledefs "github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func TestIntegrationWire05RowsRoundTripAndRetriesCollapse(t *testing.T) {
	dsn := os.Getenv("CLICKHOUSE_DSN")
	if dsn == "" {
		t.Skip("set CLICKHOUSE_DSN to a ClickHouse cluster with the xatu migrations, such as clickhouse://default:@127.0.0.1:9000/default from docker-compose")
	}

	u, err := url.Parse(dsn)
	require.NoError(t, err)

	password, _ := u.User.Password()
	client, err := ch.Dial(stdcontext.Background(), ch.Options{Address: u.Host, Database: strings.TrimPrefix(u.Path, "/"), User: u.User.Username(), Password: password})
	require.NoError(t, err)

	t.Cleanup(func() { _ = client.Close() })

	routes, err := tabledefs.All()
	require.NoError(t, err)

	for _, table := range []string{"otel_cl_context", "otel_cl_object_publication", "otel_cl_object_received", "otel_cl_object_processed", "otel_cl_object_stage", "otel_cl_traffic_context"} {
		execQuery(t, client, "SYSTEM STOP MERGES "+table+"_local")
		t.Cleanup(func() { execQuery(t, client, "SYSTEM START MERGES "+table+"_local") })
	}

	for i, f := range valid05(t) {
		t.Run(fmt.Sprintf("%s/%d", f.EventName, i), func(t *testing.T) {
			network := fmt.Sprintf("cl-fixture-%d-%d", time.Now().UnixNano(), i)

			var table string

			for attempt := range 2 {
				if attempt > 0 {
					time.Sleep(1100 * time.Millisecond)
				}

				event, err := convert(t, record05(t, f))
				require.NoError(t, err)

				event.Meta.Client.Ethereum = &xatu.ClientMeta_Ethereum{Network: &xatu.ClientMeta_Ethereum_Network{Name: network}}

				for _, r := range routes {
					if r.EventNames()[0] != event.GetEvent().GetName() {
						continue
					}

					batch := r.NewBatch()
					require.NoError(t, batch.FlattenTo(event))
					table = string(r.TableName())
					insertBatch(t, client, table, batch)
				}
			}

			where := fmt.Sprintf("meta_network_name = '%s'", network)
			require.Equal(t, []string{"2"}, selectValues(t, client, fmt.Sprintf("SELECT toString(count()) AS value FROM %s WHERE %s", table, where)))

			rows := selectValues(t, client, fmt.Sprintf("SELECT formatRowNoNewline('JSONEachRow', *) AS value FROM %s FINAL WHERE %s", table, where))
			require.Len(t, rows, 1, "the export retry collapses under FINAL")

			row := map[string]any{}
			decoder := json.NewDecoder(strings.NewReader(rows[0]))
			decoder.UseNumber()
			require.NoError(t, decoder.Decode(&row))

			for col, v := range row {
				if s, ok := v.(string); ok && strings.HasSuffix(col, "date_time") && strings.Contains(s, ".") {
					sec, frac, _ := strings.Cut(s, ".")
					row[col] = strings.TrimLeft(sec+frac, "0")
				}
			}

			require.Equal(t, f.ProcessID, row["process_id"])
			require.Equal(t, f.Schema, row["schema_version"])
			requireStored(t, f, row, nil, f.Data)
		})
	}
}

func execQuery(t *testing.T, client *ch.Client, query string) {
	t.Helper()

	require.NoError(t, client.Do(stdcontext.Background(), ch.Query{Body: query}), query)
}

func insertBatch(t *testing.T, client *ch.Client, table string, batch route.ColumnarBatch) {
	t.Helper()

	input := batch.Input()
	require.NoError(t, client.Do(stdcontext.Background(), ch.Query{
		Body:     input.Into(table),
		Input:    input,
		Settings: []ch.Setting{ch.SettingInt("insert_distributed_sync", 1)},
	}))
}

func selectValues(t *testing.T, client *ch.Client, query string) []string {
	t.Helper()

	var (
		col chproto.ColStr
		out []string
	)

	require.NoError(t, client.Do(stdcontext.Background(), ch.Query{
		Body: query,
		Settings: []ch.Setting{
			{Key: "output_format_json_quote_64bit_integers", Value: "0"},
			{Key: "date_time_output_format", Value: "unix_timestamp"},
		},
		Result: chproto.Results{{Name: "value", Data: &col}},
		OnResult: func(stdcontext.Context, chproto.Block) error {
			for i := range col.Rows() {
				out = append(out, col.Row(i))
			}

			return nil
		},
	}), query)

	return out
}
