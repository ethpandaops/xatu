package clickhouse

import (
	"reflect"
	"strings"
	"testing"

	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func TestPQTrafficNullsRoundTrip(t *testing.T) {
	row := OtelPqAggregateTrafficRow{
		EventDateTime: 1796083200123456, EventDateTimeUnixNano: 1796083200123456789,
		BucketsRxPayloadBytes: []uint64{0, 0, 7}, BucketsRxPayloadBytesNulls: []uint8{1, 0, 0},
		BucketsRxMessageCopies: []uint64{0, 0, 1}, BucketsRxMessageCopiesNulls: []uint8{1, 0, 0},
		BucketsTxPayloadBytes: []uint64{0, 0, 9}, BucketsTxPayloadBytesNulls: []uint8{1, 0, 0},
		BucketsTxMessageCopies: []uint64{0, 0, 1}, BucketsTxMessageCopiesNulls: []uint8{1, 0, 0},
	}
	message := row.ToProto()

	wire, err := proto.Marshal(message)
	if err != nil {
		t.Fatal(err)
	}

	decoded := new(OtelPqAggregateTraffic)
	if err = proto.Unmarshal(wire, decoded); err != nil {
		t.Fatal(err)
	}

	jsonBytes, err := protojson.Marshal(decoded)
	if err != nil {
		t.Fatal(err)
	}

	jsonDecoded := new(OtelPqAggregateTraffic)
	if err = protojson.Unmarshal(jsonBytes, jsonDecoded); err != nil {
		t.Fatal(err)
	}

	if !proto.Equal(message, jsonDecoded) {
		t.Fatal("binary/JSON roundtrip changed values")
	}

	for _, bitmap := range [][]bool{
		decoded.GetBucketsRxPayloadBytesNulls(),
		decoded.GetBucketsRxMessageCopiesNulls(),
		decoded.GetBucketsTxPayloadBytesNulls(),
		decoded.GetBucketsTxMessageCopiesNulls(),
	} {
		if !reflect.DeepEqual(bitmap, []bool{true, false, false}) {
			t.Fatalf("NULL/zero distinction lost: %v", bitmap)
		}
	}

	if !reflect.DeepEqual(decoded.GetBucketsRxPayloadBytes(), []uint64{0, 0, 7}) {
		t.Fatal("legacy values changed")
	}

	if decoded.GetEventDateTimeUnixNano() != 1796083200123456789 || decoded.GetEventDateTime() != 1796083200123456 {
		t.Fatal("timestamp units changed")
	}

	old := &OtelPqAggregateTraffic{BucketsRxPayloadBytes: []uint64{0, 0, 7}}
	if len(old.GetBucketsRxPayloadBytesNulls()) != 0 || old.EventDateTimeUnixNano != nil {
		t.Fatal("old producer unexpectedly reports fidelity")
	}
}

func TestPQNanosecondQueries(t *testing.T) {
	const (
		network       = "pq-devnet-1"
		lower   int64 = 1796083200123456789
		upper   int64 = lower + 1
	)

	request := &ListOtelPqAggregateReceivedRequest{
		MetaNetworkName:          &StringFilter{Filter: &StringFilter_Eq{Eq: network}},
		ReceivedDateTimeUnixNano: &Int64Filter{Filter: &Int64Filter_Between{Between: &Int64Range{Min: lower, Max: wrapperspb.Int64(upper)}}},
	}

	query, err := BuildListOtelPqAggregateReceivedQuery(request)
	if err != nil {
		t.Fatal(err)
	}

	if !strings.Contains(query.Query, "_t.received_date_time BETWEEN fromUnixTimestamp64Nano(toInt64(?)) AND fromUnixTimestamp64Nano(toInt64(?))") {
		t.Fatal(query.Query)
	}

	if !reflect.DeepEqual(query.Args, []interface{}{network, lower, upper}) {
		t.Fatalf("wrong parameter units: %v", query.Args)
	}

	if !strings.Contains(query.Query, "toUnixTimestamp64Nano(`_t`.`received_date_time`) AS `received_date_time_unix_nano`") {
		t.Fatal("nanosecond result missing")
	}

	request.ReceivedDateTime = &Int64Filter{Filter: &Int64Filter_Eq{Eq: lower / 1000}}
	if _, err = BuildListOtelPqAggregateReceivedQuery(request); err == nil {
		t.Fatal("mixed units allowed")
	}

	request.ReceivedDateTimeUnixNano = nil

	query, err = BuildListOtelPqAggregateReceivedQuery(request)
	if err != nil {
		t.Fatal(err)
	}

	if !strings.Contains(query.Query, "_t.received_date_time = fromUnixTimestamp64Micro(toInt64(?))") {
		t.Fatal("legacy filter unit changed")
	}

	if !reflect.DeepEqual(query.Args, []interface{}{network, uint64(lower / 1000)}) {
		t.Fatal("legacy args changed")
	}
}

func TestPQOriginalFieldNumbers(t *testing.T) {
	fields := new(OtelPqAggregateTraffic).ProtoReflect().Descriptor().Fields()
	if fields.ByName("buckets_rx_payload_bytes").Number() != 31 || fields.ByName("event_date_time").Number() != 12 {
		t.Fatal("legacy wire fields renumbered")
	}

	if fields.ByName("buckets_rx_payload_bytes_nulls").Number() != 100021 || fields.ByName("event_date_time_unix_nano").Number() != 200002 {
		t.Fatal("unstable companion numbers")
	}

	if new(OtelPqAggregateTraffic).ProtoReflect().Descriptor().FullName() != "clickhouse.v1.OtelPqAggregateTraffic" {
		t.Fatal("protobuf package changed")
	}
}
