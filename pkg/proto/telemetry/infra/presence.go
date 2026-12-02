package infra

import (
	"fmt"

	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
)

// NullableUInt64At reads a flattened nullable numeric value. Missing numeric
// slots contain zero on the wire, but their nonempty reason distinguishes them
// from observed zero. Consumers must never interpret the value array alone.
func NullableUInt64At(values []uint64, reasons []string, index int) (value uint64, present bool, err error) {
	if len(values) != len(reasons) {
		return 0, false, fmt.Errorf("nullable values/reasons length mismatch: %d/%d", len(values), len(reasons))
	}

	if index < 0 || index >= len(values) {
		return 0, false, fmt.Errorf("nullable value index %d out of range", index)
	}

	if reasons[index] != "" {
		if values[index] != 0 {
			return 0, false, fmt.Errorf("missing value %d has a nonzero placeholder", index)
		}

		return 0, false, nil
	}

	return values[index], true, nil
}

// ValidateNumericPresence checks all nullable numeric arrays in an infra
// protobuf, including when a producer bypasses the OTLP sentry converter.
// Validation must happen before appending any columns to a ClickHouse batch.
func ValidateNumericPresence(message proto.Message) error {
	if message == nil || !message.ProtoReflect().IsValid() {
		return fmt.Errorf("missing infra message")
	}

	m := message.ProtoReflect()

	fields := m.Descriptor().Fields()
	for i := 0; i < fields.Len(); i++ {
		f := fields.Get(i)
		if !f.IsList() || f.Kind() != protoreflect.Uint64Kind {
			continue
		}

		missing := fields.ByName(f.Name() + "_missing")
		if missing == nil {
			continue
		}

		values, reasons := m.Get(f).List(), m.Get(missing).List()
		if values.Len() != reasons.Len() {
			return fmt.Errorf("%s: nullable values/reasons length mismatch", f.Name())
		}

		for j := 0; j < values.Len(); j++ {
			if reasons.Get(j).String() != "" && values.Get(j).Uint() != 0 {
				return fmt.Errorf("%s[%d]: missing value has a nonzero placeholder", f.Name(), j)
			}
		}
	}

	return nil
}
