package clmimicry

import "google.golang.org/protobuf/types/known/wrapperspb"

// protoMessageSizes preserves independently available measurements and copies
// their values so a caller cannot mutate an already constructed event.
func (m *TraceEventPayloadMetaData) protoMessageSizes() (
	compressed, uncompressed *wrapperspb.UInt32Value,
	source *wrapperspb.StringValue,
) {
	if m.MsgSizeCompressed != nil {
		compressed = wrapperspb.UInt32(*m.MsgSizeCompressed)
	}

	if m.MsgSizeUncompressed != nil {
		uncompressed = wrapperspb.UInt32(*m.MsgSizeUncompressed)
	}

	if m.MsgSizeSource != nil {
		source = wrapperspb.String(*m.MsgSizeSource)
	}

	return compressed, uncompressed, source
}
