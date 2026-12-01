package timestamp

import (
	"testing"
	"time"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/stretchr/testify/require"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

func TestSourceRoundTripAndCorrections(t *testing.T) {
	raw := time.Unix(1796148000, 123456789)
	for _, delta := range []time.Duration{0, 1234567, -1234567, 123, -123} {
		event := &xatu.Event{DateTime: timestamppb.New(raw.Add(delta)), SourceTime: Source(raw, Identity{
			ClockID: "emitter-clock", ProcessID: "emitter-process", HostID: "emitter-host",
			Basis: xatu.SourceTime_SYSTEM_WALL, PrecisionNs: 1, Capture: "callback",
		})}
		require.NoError(t, Validate(event))

		for _, jsonEncoding := range []bool{false, true} {
			var (
				data []byte
				err  error
			)
			if jsonEncoding {
				data, err = protojson.Marshal(event)
			} else {
				data, err = event.MarshalVT()
			}

			require.NoError(t, err)

			var decoded xatu.Event
			if jsonEncoding {
				err = protojson.Unmarshal(data, &decoded)
			} else {
				err = decoded.UnmarshalVT(data)
			}

			require.NoError(t, err)
			require.True(t, proto.Equal(event, &decoded))
			require.Equal(t, delta, decoded.GetDateTime().AsTime().Sub(decoded.GetSourceTime().GetOriginalDateTime().AsTime()))
		}
	}
}

func TestSourceUnknownAndLegacyPresence(t *testing.T) {
	require.NoError(t, Validate(nil))

	legacy := &xatu.Event{DateTime: timestamppb.New(time.Unix(0, 0))}
	require.NoError(t, Validate(legacy))
	require.Nil(t, legacy.GetSourceTime())

	unknown := Source(time.UnixMilli(1796148000123), Identity{})
	require.Equal(t, xatu.SourceTime_EXTERNAL_UNKNOWN, unknown.GetBasis())
	require.Empty(t, unknown.GetHostId())
	require.Nil(t, unknown.GetPrecisionNs())

	known := Source(time.Unix(0, 0), Identity{Basis: xatu.SourceTime_SYSTEM_WALL, PrecisionNs: 1000000})
	legacy.SourceTime = known
	require.NoError(t, Validate(legacy)) // Epoch zero is a real timestamp, not absence.

	known.PrecisionNs = wrapperspb.UInt64(0)

	require.Error(t, Validate(legacy))

	known.PrecisionNs = nil
	known.OriginalDateTime = timestamppb.New(time.Date(2500, 1, 1, 0, 0, 0, 0, time.UTC))

	require.Error(t, Validate(legacy))

	known.OriginalDateTime = nil

	require.Error(t, Validate(legacy))
}

func TestEventWireFieldNumbersUnchanged(t *testing.T) {
	f := (&xatu.Event{}).ProtoReflect().Descriptor().Fields()
	for name, number := range map[string]int{"name": 1, "date_time": 2, "id": 3, "source_time": 4} {
		require.Equal(t, number, int(f.ByName(protoreflect.Name(name)).Number()))
	}
}
