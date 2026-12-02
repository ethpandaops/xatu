package infra

import (
	"encoding/json"
	"errors"
	"strconv"

	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
)

func fromOTLP(v *commonv1.AnyValue, depth int, budget *int) (any, error) {
	*budget--
	if depth > 32 || *budget < 0 {
		return nil, errors.New("traffic nesting/value budget exceeded")
	}

	switch v := v.GetValue().(type) {
	case *commonv1.AnyValue_StringValue:
		return v.StringValue, nil
	case *commonv1.AnyValue_IntValue:
		return json.Number(strconv.FormatInt(v.IntValue, 10)), nil
	case *commonv1.AnyValue_BoolValue:
		return v.BoolValue, nil
	case *commonv1.AnyValue_ArrayValue:
		out := make([]any, 0, len(v.ArrayValue.GetValues()))
		for _, item := range v.ArrayValue.GetValues() {
			x, err := fromOTLP(item, depth+1, budget)
			if err != nil {
				return nil, err
			}

			out = append(out, x)
		}

		return out, nil
	case *commonv1.AnyValue_KvlistValue:
		out := map[string]any{}
		for _, item := range v.KvlistValue.GetValues() {
			if _, ok := out[item.GetKey()]; ok {
				return nil, errors.New("duplicate nested key")
			}

			x, err := fromOTLP(item.GetValue(), depth+1, budget)
			if err != nil {
				return nil, err
			}

			out[item.GetKey()] = x
		}

		return out, nil
	case nil:
		return nil, nil //nolint:nilnil // OTLP Empty represents the contract's explicit nullable width.
	default:
		return nil, errors.New("traffic attributes require exact string/integer/map/array/bool/null values")
	}
}
