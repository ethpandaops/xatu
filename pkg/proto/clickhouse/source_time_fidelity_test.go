package clickhouse

import (
	"reflect"
	"strings"
	"testing"

	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
)

func TestSourceTimeQueryRoundTrip(t *testing.T) {
	raw := int64(1796083200123456789)
	for _, delta := range []int64{-1234567, 0, 1234567} {
		corrected := raw + delta
		basis := "system_wall"
		precision := uint64(1000000)
		row := Libp2PPublishMessageRow{MetaSourceDateTimeUnixNano: &raw, MetaSourceCorrectedDateTimeUnixNano: &corrected, MetaSourceTimeBasis: &basis, MetaSourceTimePrecisionNs: &precision}
		value := row.ToProto()

		wire, err := proto.Marshal(value)
		if err != nil {
			t.Fatal(err)
		}

		decoded := new(Libp2PPublishMessage)
		if err = proto.Unmarshal(wire, decoded); err != nil {
			t.Fatal(err)
		}

		text, err := protojson.Marshal(decoded)
		if err != nil {
			t.Fatal(err)
		}

		if !strings.Contains(string(text), `"1796083200123456789"`) {
			t.Fatal("nanoseconds not JSON integer string")
		}

		fromJSON := new(Libp2PPublishMessage)
		if err = protojson.Unmarshal(text, fromJSON); err != nil {
			t.Fatal(err)
		}

		if !proto.Equal(value, fromJSON) {
			t.Fatal("precision/presence changed")
		}

		if fromJSON.GetMetaSourceCorrectedDateTimeUnixNano().GetValue()-fromJSON.GetMetaSourceDateTimeUnixNano().GetValue() != delta {
			t.Fatal("signed correction changed")
		}
	}

	old := (&Libp2PPublishMessageRow{}).ToProto()
	if old.GetMetaSourceDateTimeUnixNano() != nil || old.GetMetaSourceCorrectedDateTimeUnixNano() != nil || old.GetMetaSourceTimePrecisionNs() != nil {
		t.Fatal("old producer gained false zero metadata")
	}

	zero := int64(0)
	if (&Libp2PPublishMessageRow{MetaSourceDateTimeUnixNano: &zero}).ToProto().GetMetaSourceDateTimeUnixNano() == nil {
		t.Fatal("epoch zero became missing")
	}

	query, err := BuildListLibp2PPublishMessageQuery(&ListLibp2PPublishMessageRequest{MetaNetworkName: &StringFilter{Filter: &StringFilter_Eq{Eq: "test"}}, MetaSourceDateTimeUnixNano: &NullableInt64Filter{Filter: &NullableInt64Filter_Eq{Eq: raw}}})
	if err != nil {
		t.Fatal(err)
	}

	if !strings.Contains(query.Query, "fromUnixTimestamp64Nano(toInt64(?))") || !strings.Contains(query.Query, "toUnixTimestamp64Nano(`_t`.`meta_source_corrected_date_time`)") {
		t.Fatal("exact query conversion missing")
	}

	if !reflect.DeepEqual(query.Args, []any{"test", raw}) {
		t.Fatal(query.Args)
	}
}
