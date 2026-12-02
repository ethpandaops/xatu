//nolint:goconst // Explicit table/column names and boundary values make each wire round trip reviewable.
package clickhouse

import (
	"context"
	"fmt"
	"os"
	"testing"
	"time"

	ch "github.com/ClickHouse/clickhouse-go/v2"
	"github.com/ClickHouse/clickhouse-go/v2/lib/driver"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

// An opt-in database round trip against a disposable database with the Xatu migrations applied.
func TestMessageSizeStorageRoundTrip(t *testing.T) {
	addr := os.Getenv("XATU_TEST_CLICKHOUSE_ADDR")
	if addr == "" {
		t.Skip("set XATU_TEST_CLICKHOUSE_ADDR to a disposable migrated ClickHouse")
	}

	conn, err := ch.Open(&ch.Options{Addr: []string{addr}, Auth: ch.Auth{Database: "default"}})
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()

	ctx := context.Background()
	network := fmt.Sprintf("size-test-%d", time.Now().UnixNano())

	t.Run("beacon_block", func(t *testing.T) { checkBeaconBlockSize(t, ctx, conn, network) })
	t.Run("aggregate_and_proof", func(t *testing.T) { checkAggregateAndProofSize(t, ctx, conn, network) })
	t.Run("execution_payload_envelope", func(t *testing.T) { checkExecutionPayloadEnvelopeSize(t, ctx, conn, network) })
}
func assertStoredSize(t *testing.T, i int, c, u *wrapperspb.UInt32Value, source string) {
	t.Helper()

	wantC := []*wrapperspb.UInt32Value{nil, wrapperspb.UInt32(0), wrapperspb.UInt32(20), nil}[i]

	wantU := []*wrapperspb.UInt32Value{nil, wrapperspb.UInt32(0), wrapperspb.UInt32(100), wrapperspb.UInt32(100)}[i]
	if !proto.Equal(c, wantC) || !proto.Equal(u, wantU) {
		t.Fatalf("row %d: compressed=%v uncompressed=%v", i, c, u)
	}

	if source != []string{"", "snappy_cache", "snappy_cache", "decompressed_fallback"}[i] {
		t.Fatalf("source=%q", source)
	}
}

func TestMessageSizeQueryFieldNumbers(t *testing.T) {
	assertQueryTags(t, (&ListLibp2PGossipsubBeaconBlockRequest{}).ProtoReflect().Descriptor(), map[protoreflect.Name]protoreflect.FieldNumber{"page_size": 35, "page_token": 36, "order_by": 37, "message_size_compressed": 1001, "message_size_uncompressed": 1002, "message_size_source": 1003})
	assertQueryTags(t, (&ListLibp2PGossipsubAggregateAndProofRequest{}).ProtoReflect().Descriptor(), map[protoreflect.Name]protoreflect.FieldNumber{"page_size": 42, "page_token": 43, "order_by": 44, "message_size_compressed": 1001, "message_size_uncompressed": 1002, "message_size_source": 1003})
	assertQueryTags(t, (&ListLibp2PGossipsubExecutionPayloadEnvelopeRequest{}).ProtoReflect().Descriptor(), map[protoreflect.Name]protoreflect.FieldNumber{"page_size": 38, "page_token": 39, "order_by": 40, "message_size_compressed": 1001, "message_size_uncompressed": 1002, "message_size_source": 1003})
}
func assertQueryTags(t *testing.T, d protoreflect.MessageDescriptor, tags map[protoreflect.Name]protoreflect.FieldNumber) {
	t.Helper()

	for name, want := range tags {
		if got := d.Fields().ByName(name).Number(); got != want {
			t.Errorf("%s.%s tag=%d want=%d; run scripts/fix-gossip-size-query-tags.py", d.Name(), name, got, want)
		}
	}
}

func checkBeaconBlockSize(t *testing.T, ctx context.Context, conn driver.Conn, network string) {
	t.Helper()

	table := "libp2p_gossipsub_beacon_block"
	for i, values := range []string{"NULL,NULL,''", "0,0,'snappy_cache'", "20,100,'snappy_cache'", "NULL,100,'decompressed_fallback'"} {
		query := fmt.Sprintf("INSERT INTO %s_local (updated_date_time,event_date_time,slot_start_date_time,meta_network_name,message_id,message_size,message_size_compressed,message_size_uncompressed,message_size_source) VALUES (now(),now(),now(),?, ?,123,%s)", table, values)
		if err := conn.Exec(ctx, query, network, fmt.Sprint(i)); err != nil {
			t.Fatal(err)
		}
	}

	query, err := BuildListLibp2PGossipsubBeaconBlockQuery(&ListLibp2PGossipsubBeaconBlockRequest{MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: network}}, OrderBy: "message_id", PageSize: 10})
	if err != nil {
		t.Fatal(err)
	}

	rows, err := conn.Query(ctx, query.Query, query.Args...)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()

	count := 0

	for rows.Next() {
		var row Libp2PGossipsubBeaconBlockRow
		if err := rows.ScanStruct(&row); err != nil {
			t.Fatal(err)
		}

		encoded, err := proto.Marshal(row.ToProto())
		if err != nil {
			t.Fatal(err)
		}

		var result Libp2PGossipsubBeaconBlock
		if err := proto.Unmarshal(encoded, &result); err != nil {
			t.Fatal(err)
		}

		assertStoredSize(t, count, result.GetMessageSizeCompressed(), result.GetMessageSizeUncompressed(), result.GetMessageSizeSource())

		if result.GetMessageSize() != 123 {
			t.Fatal("legacy size changed")
		}

		count++
	}

	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}

	if count != 4 {
		t.Fatalf("rows=%d", count)
	}
}

func checkAggregateAndProofSize(t *testing.T, ctx context.Context, conn driver.Conn, network string) {
	t.Helper()

	table := "libp2p_gossipsub_aggregate_and_proof"
	for i, values := range []string{"NULL,NULL,''", "0,0,'snappy_cache'", "20,100,'snappy_cache'", "NULL,100,'decompressed_fallback'"} {
		query := fmt.Sprintf("INSERT INTO %s_local (updated_date_time,event_date_time,slot_start_date_time,meta_network_name,message_id,message_size,message_size_compressed,message_size_uncompressed,message_size_source) VALUES (now(),now(),now(),?, ?,123,%s)", table, values)
		if err := conn.Exec(ctx, query, network, fmt.Sprint(i)); err != nil {
			t.Fatal(err)
		}
	}

	query, err := BuildListLibp2PGossipsubAggregateAndProofQuery(&ListLibp2PGossipsubAggregateAndProofRequest{MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: network}}, OrderBy: "message_id", PageSize: 10})
	if err != nil {
		t.Fatal(err)
	}

	rows, err := conn.Query(ctx, query.Query, query.Args...)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()

	count := 0

	for rows.Next() {
		var row Libp2PGossipsubAggregateAndProofRow
		if err := rows.ScanStruct(&row); err != nil {
			t.Fatal(err)
		}

		encoded, err := proto.Marshal(row.ToProto())
		if err != nil {
			t.Fatal(err)
		}

		var result Libp2PGossipsubAggregateAndProof
		if err := proto.Unmarshal(encoded, &result); err != nil {
			t.Fatal(err)
		}

		assertStoredSize(t, count, result.GetMessageSizeCompressed(), result.GetMessageSizeUncompressed(), result.GetMessageSizeSource())

		if result.GetMessageSize() != 123 {
			t.Fatal("legacy size changed")
		}

		count++
	}

	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}

	if count != 4 {
		t.Fatalf("rows=%d", count)
	}
}

func checkExecutionPayloadEnvelopeSize(t *testing.T, ctx context.Context, conn driver.Conn, network string) {
	t.Helper()

	table := "libp2p_gossipsub_execution_payload_envelope"
	for i, values := range []string{"NULL,NULL,''", "0,0,'snappy_cache'", "20,100,'snappy_cache'", "NULL,100,'decompressed_fallback'"} {
		query := fmt.Sprintf("INSERT INTO %s_local (updated_date_time,event_date_time,slot_start_date_time,meta_network_name,message_id,message_size,message_size_compressed,message_size_uncompressed,message_size_source) VALUES (now(),now(),now(),?, ?,123,%s)", table, values)
		if err := conn.Exec(ctx, query, network, fmt.Sprint(i)); err != nil {
			t.Fatal(err)
		}
	}

	query, err := BuildListLibp2PGossipsubExecutionPayloadEnvelopeQuery(&ListLibp2PGossipsubExecutionPayloadEnvelopeRequest{SlotStartDateTime: &UInt32Filter{Filter: &UInt32Filter_Gte{Gte: 0}}, MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: network}}, OrderBy: "message_id", PageSize: 10})
	if err != nil {
		t.Fatal(err)
	}

	rows, err := conn.Query(ctx, query.Query, query.Args...)
	if err != nil {
		t.Fatal(err)
	}
	defer rows.Close()

	count := 0

	for rows.Next() {
		var row Libp2PGossipsubExecutionPayloadEnvelopeRow
		if err := rows.ScanStruct(&row); err != nil {
			t.Fatal(err)
		}

		encoded, err := proto.Marshal(row.ToProto())
		if err != nil {
			t.Fatal(err)
		}

		var result Libp2PGossipsubExecutionPayloadEnvelope
		if err := proto.Unmarshal(encoded, &result); err != nil {
			t.Fatal(err)
		}

		assertStoredSize(t, count, result.GetMessageSizeCompressed(), result.GetMessageSizeUncompressed(), result.GetMessageSizeSource())

		if result.GetMessageSize() != 123 {
			t.Fatal("legacy size changed")
		}

		count++
	}

	if err := rows.Err(); err != nil {
		t.Fatal(err)
	}

	if count != 4 {
		t.Fatalf("rows=%d", count)
	}
}
