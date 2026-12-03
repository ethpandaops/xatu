package walk

import (
	"encoding"
	"encoding/json"
	"fmt"
	"os"
	"reflect"
	"strings"
	"time"

	"github.com/creasty/defaults"

	"github.com/ethpandaops/xatu/pkg/configenv"
	"github.com/ethpandaops/xatu/pkg/output"
	chSink "github.com/ethpandaops/xatu/pkg/output/clickhouse"
	"github.com/ethpandaops/xatu/pkg/output/http"
	"github.com/ethpandaops/xatu/pkg/output/kafka"
	"github.com/ethpandaops/xatu/pkg/output/s3blobstore"
	"github.com/ethpandaops/xatu/pkg/output/stdout"
	xatuSink "github.com/ethpandaops/xatu/pkg/output/xatu"
)

type Unmarshaler interface {
	Unmarshal(v any) error
}

// RawResolver decodes a RawMessage field into its typed, defaulted config. It
// receives the struct that holds the field, so it can read a discriminator
// such as `type`.
type RawResolver func(parent reflect.Value, raw Unmarshaler) (any, error)

var (
	durationType = reflect.TypeOf(time.Duration(0))
	Resolvers    = map[reflect.Type]RawResolver{
		reflect.TypeOf(output.Config{}): resolveOutput,
	}
)

func Typed(raw Unmarshaler, conf any) (any, error) {
	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	if err := raw.Unmarshal(conf); err != nil {
		return nil, err
	}

	return conf, nil
}

func resolveOutput(parent reflect.Value, raw Unmarshaler) (any, error) {
	c, ok := parent.Interface().(output.Config)
	if !ok {
		return nil, fmt.Errorf("unexpected parent %s", parent.Type())
	}

	switch c.SinkType {
	case output.SinkTypeHTTP:
		return Typed(raw, &http.Config{})
	case output.SinkTypeStdOut:
		return Typed(raw, &stdout.Config{})
	case output.SinkTypeXatu:
		return Typed(raw, &xatuSink.Config{})
	case output.SinkTypeKafka:
		return Typed(raw, &kafka.Config{})
	case output.SinkTypeClickhouse:
		return Typed(raw, &chSink.Config{})
	case output.SinkTypeS3BlobStore:
		return Typed(raw, &s3blobstore.Config{})
	default:
		return Generic(raw)
	}
}

func Generic(raw Unmarshaler) (any, error) {
	var m any
	if err := raw.Unmarshal(&m); err != nil {
		return nil, err
	}

	return m, nil
}

func fieldName(f reflect.StructField) (string, bool, bool) {
	tag := f.Tag.Get("yaml")
	if tag == "-" {
		return "", false, true
	}

	parts := strings.Split(tag, ",")
	inline := false

	for _, p := range parts[1:] {
		if p == "inline" {
			inline = true
		}
	}

	if parts[0] == "" {
		return strings.ToLower(f.Name), inline, false
	}

	return parts[0], inline, false
}

func Walk(v reflect.Value) (any, error) {
	if !v.IsValid() {
		return nil, nil
	}

	if v.Type() == durationType {
		return time.Duration(v.Int()).String(), nil
	}

	if u, ok := asUnmarshaler(v); ok {
		return Generic(u)
	}

	if v.Kind() == reflect.Struct && v.CanInterface() {
		if m, ok := v.Interface().(encoding.TextMarshaler); ok {
			text, err := m.MarshalText()

			return string(text), err
		}
	}

	switch v.Kind() {
	case reflect.Ptr, reflect.Interface:
		if v.IsNil() {
			return nil, nil
		}

		return Walk(v.Elem())
	case reflect.Struct:
		out := map[string]any{}
		if err := walkStruct(v, out); err != nil {
			return nil, err
		}

		return out, nil
	case reflect.Map:
		if v.IsNil() {
			return nil, nil
		}

		out := map[string]any{}

		for _, k := range v.MapKeys() {
			val, err := Walk(v.MapIndex(k))
			if err != nil {
				return nil, err
			}

			out[fmt.Sprint(k.Interface())] = val
		}

		return out, nil
	case reflect.Slice, reflect.Array:
		if v.Kind() == reflect.Slice && v.IsNil() {
			return nil, nil
		}

		out := make([]any, 0, v.Len())

		for i := 0; i < v.Len(); i++ {
			val, err := Walk(v.Index(i))
			if err != nil {
				return nil, err
			}

			out = append(out, val)
		}

		return out, nil
	default:
		return v.Interface(), nil
	}
}

func asUnmarshaler(v reflect.Value) (Unmarshaler, bool) {
	if v.Kind() == reflect.Ptr && v.IsNil() {
		return nil, false
	}

	if v.CanInterface() {
		if u, ok := v.Interface().(Unmarshaler); ok && v.Kind() == reflect.Ptr {
			return u, true
		}
	}

	return nil, false
}

func walkStruct(v reflect.Value, out map[string]any) error {
	t := v.Type()
	resolver := Resolvers[t]

	for i := 0; i < t.NumField(); i++ {
		f := t.Field(i)
		if !f.IsExported() {
			continue
		}

		name, inline, skip := fieldName(f)
		if skip {
			continue
		}

		fv := v.Field(i)

		if inline {
			inner := fv
			if inner.Kind() == reflect.Ptr {
				if inner.IsNil() {
					continue
				}

				inner = inner.Elem()
			}

			if err := walkStruct(inner, out); err != nil {
				return err
			}

			continue
		}

		if u, ok := asUnmarshaler(fv); ok && resolver != nil {
			val, err := resolver(v, u)
			if err != nil {
				return fmt.Errorf("%s.%s: %w", t, name, err)
			}

			typedVal, err := Walk(reflect.ValueOf(val))
			if err != nil {
				return err
			}

			out[name] = typedVal

			continue
		}

		val, err := Walk(fv)
		if err != nil {
			return fmt.Errorf("%s.%s: %w", t, name, err)
		}

		out[name] = val
	}

	return nil
}

func DecodeInto[T any](file string, conf *T, strict bool, defaultsAfter bool) (*T, error) {
	data, err := os.ReadFile(file)
	if err != nil {
		return nil, err
	}

	if !defaultsAfter {
		if err := defaults.Set(conf); err != nil {
			return nil, err
		}
	}

	if strict {
		err = configenv.DecodeStrict(data, conf)
	} else {
		err = configenv.Decode(data, conf)
	}

	if err != nil {
		return nil, err
	}

	if defaultsAfter {
		if err := defaults.Set(conf); err != nil {
			return nil, err
		}
	}

	return conf, nil
}

// Print writes {"effective": <conf>} as indented JSON.
func Print(conf any) error {
	effective, err := Walk(reflect.ValueOf(conf))
	if err != nil {
		return err
	}

	enc := json.NewEncoder(os.Stdout)
	enc.SetIndent("", "  ")

	return enc.Encode(map[string]any{"effective": effective})
}
