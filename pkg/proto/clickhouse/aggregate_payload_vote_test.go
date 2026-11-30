package clickhouse

import (
	"math"
	"testing"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/reflect/protoreflect"
)

func TestAggregateOriginalDataIndexReadModel(t *testing.T) {
	for _, value := range []*uint64{nil, uint64Ptr(0), uint64Ptr(1), uint64Ptr(math.MaxUint64)} {
		row := &Libp2PGossipsubAggregateAndProofRow{AttestationDataIndex: value}
		converted := row.ToProto().GetAttestationDataIndex()
		if value == nil {
			require.Nil(t, converted)
		} else {
			require.NotNil(t, converted)
			require.Equal(t, *value, converted.GetValue())
		}
	}
	request := &ListLibp2PGossipsubAggregateAndProofRequest{
		MetaNetworkName:      &StringFilter{Filter: &StringFilter_Eq{Eq: "pq-devnet-1"}},
		AttestationDataIndex: &NullableUInt64Filter{Filter: &NullableUInt64Filter_Eq{Eq: 0}},
	}
	query, err := BuildListLibp2PGossipsubAggregateAndProofQuery(request)
	require.NoError(t, err)
	require.Contains(t, query.Query, "attestation_data_index")
	require.Contains(t, query.Args, uint64(0))

	// Pagination tags and message names are part of the existing read API.
	descriptor := request.ProtoReflect().Descriptor()
	require.Equal(t, protoreflect.FullName("clickhouse.v1.ListLibp2pGossipsubAggregateAndProofRequest"), descriptor.FullName())
	for field, tag := range map[protoreflect.Name]protoreflect.FieldNumber{"page_size": 41, "page_token": 42, "order_by": 43, "attestation_data_index": 44} {
		require.Equal(t, tag, descriptor.Fields().ByName(field).Number())
	}
	require.Equal(t, protoreflect.FieldNumber(51), (&Libp2PGossipsubAggregateAndProof{}).ProtoReflect().Descriptor().Fields().ByName("attestation_data_index").Number())
}

func uint64Ptr(value uint64) *uint64 { return &value }
