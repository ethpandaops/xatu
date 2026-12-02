package infra

import (
	"math"
	"testing"

	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/proto"
)

const testMissingReason = "not_observed"

func TestNumericPresenceSurvivesProtobuf(t *testing.T) {
	input := &NetworkSamples{ObservationsValues: []uint64{0, 0, 17, math.MaxUint64}, ObservationsValuesMissing: []string{testMissingReason, "", "", ""}}
	wire, err := proto.Marshal(input)
	require.NoError(t, err)

	var output NetworkSamples
	require.NoError(t, proto.Unmarshal(wire, &output))
	require.NoError(t, ValidateNumericPresence(&output))

	for i, want := range []bool{false, true, true, true} {
		value, present, err := NullableUInt64At(output.GetObservationsValues(), output.GetObservationsValuesMissing(), i)
		require.NoError(t, err)
		require.Equal(t, want, present)
		require.Equal(t, input.GetObservationsValues()[i], value)
	}
}

func TestRejectMalformedNumericPresence(t *testing.T) {
	for _, message := range []proto.Message{
		&NetworkSamples{ObservationsValues: []uint64{0}},
		&NetworkSamples{ObservationsValuesMissing: []string{testMissingReason}},
		&NetworkSamples{ObservationsValues: []uint64{7}, ObservationsValuesMissing: []string{testMissingReason}},
		&NetworkContext{SourcesMetricsWidthBits: []uint64{64}, SourcesMetricsWidthBitsMissing: []string{"unknown"}},
		&NetworkContext{HostProviderCapsValidFromUnixNs: []uint64{0}},
	} {
		require.Error(t, ValidateNumericPresence(message))
	}

	for _, index := range []int{-1, 1} {
		_, _, err := NullableUInt64At([]uint64{0}, []string{""}, index)
		require.Error(t, err)
	}

	_, _, err := NullableUInt64At([]uint64{0}, nil, 0)
	require.Error(t, err)
	_, _, err = NullableUInt64At([]uint64{1}, []string{testMissingReason}, 0)
	require.Error(t, err)
}
