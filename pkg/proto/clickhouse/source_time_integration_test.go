package clickhouse

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"strings"
	"testing"
	"time"

	ch "github.com/ClickHouse/ch-go"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	_ "github.com/ethpandaops/xatu/pkg/clickhouse/route/all"
	libp2ppb "github.com/ethpandaops/xatu/pkg/proto/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/timestamp"
	"github.com/google/uuid"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

// Opt in only against an isolated local ClickHouse with the repository migrations.
// Creates and drops its own UUID-named database; never truncates existing tables.
//
//nolint:gocyclo // One end-to-end test checks the paired old/new storage contract across all edge cases.
func TestSourceTimeClickHouseRoundTrip(t *testing.T) {
	address, httpURL := os.Getenv("XATU_SOURCE_TIME_TEST_NATIVE"), os.Getenv("XATU_SOURCE_TIME_TEST_HTTP")
	if address == "" || httpURL == "" {
		t.Skip("set both XATU_SOURCE_TIME_TEST_NATIVE and XATU_SOURCE_TIME_TEST_HTTP for isolated integration test")
	}

	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()

	request := func(query string) string {
		t.Helper()

		req, err := http.NewRequestWithContext(ctx, http.MethodPost, httpURL, strings.NewReader(query))
		if err != nil {
			t.Fatal(err)
		}

		res, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()

		data, err := io.ReadAll(io.LimitReader(res.Body, 4<<20))
		if err != nil {
			t.Fatal(err)
		}

		if res.StatusCode != http.StatusOK {
			t.Fatalf("ClickHouse HTTP %d: %s", res.StatusCode, data)
		}

		return string(data)
	}
	db := "source_time_" + strings.ReplaceAll(uuid.NewString(), "-", "")

	request("CREATE DATABASE " + db)
	defer request("DROP DATABASE " + db)

	request("CREATE TABLE " + db + ".libp2p_publish_message AS default.libp2p_publish_message_local ENGINE=Memory")

	client, err := ch.Dial(ctx, ch.Options{Address: address, Database: db})
	if err != nil {
		t.Fatal(err)
	}
	defer client.Close()

	routes, err := route.All()
	if err != nil {
		t.Fatal(err)
	}

	var batch route.ColumnarBatch

	for _, r := range routes {
		if r.TableName() == "libp2p_publish_message" {
			batch = r.NewBatch()
		}
	}

	if batch == nil {
		t.Fatal("missing write route")
	}

	type expected struct {
		raw, corrected int64
		precision      uint64
		basis          string
		absent         bool
	}

	want := map[string]expected{}

	base := time.Unix(1796083200, 123456789).UTC()
	for i, delta := range []time.Duration{-1234567, 0, 1234567, 0, 0, 0} {
		raw := base
		precision := uint64(1)

		if i == 4 {
			raw = raw.Truncate(time.Millisecond)
			precision = 1000000
		}

		if i == 5 {
			raw = time.Unix(0, 0).UTC()
		}

		id := fmt.Sprint(i)

		event := &xatu.DecoratedEvent{Event: &xatu.Event{Name: xatu.Event_LIBP2P_TRACE_PUBLISH_MESSAGE, DateTime: timestamppb.New(raw.Add(delta)), SourceTime: timestamp.Source(raw, timestamp.Identity{Basis: xatu.SourceTime_SYSTEM_WALL, ClockID: "source-clock", ProcessID: "source-process", PrecisionNs: precision})}, Meta: &xatu.Meta{Client: &xatu.ClientMeta{Id: "different-collector", ClockDriftMs: wrapperspb.Int64(delta.Milliseconds()), Ethereum: &xatu.ClientMeta_Ethereum{Network: &xatu.ClientMeta_Ethereum_Network{Name: db}}}}, Data: &xatu.DecoratedEvent_Libp2PTracePublishMessage{Libp2PTracePublishMessage: &libp2ppb.PublishMessage{MsgId: wrapperspb.String(id)}}}
		if i == 3 {
			event.Event.SourceTime = nil
			event.Meta.Client.ClockDriftMs = nil
		}

		if err = timestamp.Validate(event.GetEvent()); err != nil {
			t.Fatal(err)
		}

		if err = batch.FlattenTo(event); err != nil {
			t.Fatal(err)
		}

		want[id] = expected{raw.UnixNano(), raw.Add(delta).UnixNano(), precision, "system_wall", i == 3}
	}

	input := batch.Input()
	if err = client.Do(ctx, ch.Query{Body: input.Into("libp2p_publish_message"), Input: input}); err != nil {
		t.Fatal(err)
	}

	query, err := BuildListLibp2PPublishMessageQuery(&ListLibp2PPublishMessageRequest{MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: db}}}, WithDatabase(db))
	if err != nil {
		t.Fatal(err)
	}

	if len(query.Args) != 1 || query.Args[0] != db {
		t.Fatal("unexpected generated query parameters")
	}

	sql := strings.Replace(query.Query, "?", "'"+db+"'", 1) + " SETTINGS output_format_json_quote_64bit_integers=0 FORMAT JSONEachRow"
	rows := bufio.NewScanner(strings.NewReader(request(sql)))
	count := 0

	for rows.Scan() {
		var row Libp2PPublishMessageRow
		if err = json.Unmarshal(rows.Bytes(), &row); err != nil {
			t.Fatal(err)
		}

		expected, ok := want[row.MessageId]
		if !ok {
			t.Fatal("unexpected row")
		}

		value := row.ToProto()
		if expected.absent {
			if value.GetMetaSourceDateTimeUnixNano() != nil || value.GetMetaSourceCorrectedDateTimeUnixNano() != nil || value.GetMetaSourceTimeBasis() != nil {
				t.Fatal("old producer metadata did not remain NULL")
			}
		} else {
			if value.GetMetaSourceDateTimeUnixNano() == nil || value.GetMetaSourceDateTimeUnixNano().GetValue() != expected.raw || value.GetMetaSourceCorrectedDateTimeUnixNano() == nil || value.GetMetaSourceCorrectedDateTimeUnixNano().GetValue() != expected.corrected {
				t.Fatalf("exact timestamps changed: %v", value)
			}

			if value.GetMetaSourceTimePrecisionNs().GetValue() != expected.precision || value.GetMetaSourceTimeBasis().GetValue() != expected.basis || value.GetMetaSourceProcessId().GetValue() != "source-process" || value.GetMetaSourceHostId() != nil {
				t.Fatal("identity, precision or unknown host changed")
			}
		}

		if expected.absent {
			if value.GetMetaClientClockDrift() != nil {
				t.Fatal("missing signed correction did not remain NULL")
			}
		} else if value.GetMetaClientClockDrift() == nil || value.GetMetaClientClockDrift().GetValue() != (expected.corrected-expected.raw)/int64(time.Millisecond) {
			t.Fatal("signed client correction changed")
		}
		// Existing query timestamp remains microseconds of millisecond storage.
		if value.GetEventDateTime() != expected.corrected/int64(time.Millisecond)*1000 {
			t.Fatal("existing timestamp semantics changed")
		}

		count++
	}

	if err = rows.Err(); err != nil {
		t.Fatal(err)
	}

	if count != len(want) {
		t.Fatalf("got %d rows, want %d", count, len(want))
	}
}
