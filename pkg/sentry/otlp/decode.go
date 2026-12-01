package otlp

import (
	"fmt"
	"math"
	"regexp"
	"strconv"

	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	"google.golang.org/protobuf/types/known/wrapperspb"
)

const maxSafeInteger = 1<<53 - 1

var (
	uuidPattern    = regexp.MustCompile(`^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$`)
	decimalPattern = regexp.MustCompile(`^(0|[1-9]\d{0,18})$`)
)

// IsUUID reports whether s is a hyphenated UUID.
func IsUUID(s string) bool {
	return uuidPattern.MatchString(s)
}

// Decoder decodes typed values from OTLP attributes. It keeps the first
// failure, so a converter can decode a whole record and check Err once.
type Decoder struct {
	err error
}

// Err returns the first decoding failure.
func (d *Decoder) Err() error {
	return d.err
}

// Fail records a decoding failure at path unless one is already recorded.
func (d *Decoder) Fail(path, format string, args ...any) {
	if d.err == nil {
		d.err = fmt.Errorf("%s: %s", path, fmt.Sprintf(format, args...))
	}
}

// Object returns the attribute list kvs as an object, failing on duplicate
// keys.
func (d *Decoder) Object(path string, kvs []*commonv1.KeyValue) *Object {
	o := &Object{
		d:      d,
		path:   path,
		keys:   make([]string, 0, len(kvs)),
		values: make(map[string]*commonv1.AnyValue, len(kvs)),
		used:   make(map[string]bool, len(kvs)),
	}

	for _, kv := range kvs {
		if _, ok := o.values[kv.GetKey()]; ok {
			d.Fail(o.Path(kv.GetKey()), "duplicate key")

			continue
		}

		o.keys = append(o.keys, kv.GetKey())
		o.values[kv.GetKey()] = kv.GetValue()
	}

	return o
}

// ObjectValue decodes v as a map, or fails and returns an empty object.
func (d *Decoder) ObjectValue(path string, v *commonv1.AnyValue) *Object {
	kvlist, ok := v.GetValue().(*commonv1.AnyValue_KvlistValue)
	if !ok {
		d.Fail(path, "want a map, got %s", kind(v))

		return d.Object(path, nil)
	}

	return d.Object(path, kvlist.KvlistValue.GetValues())
}

// StringValue decodes v as a non-empty string.
func (d *Decoder) StringValue(path string, v *commonv1.AnyValue) string {
	s, ok := v.GetValue().(*commonv1.AnyValue_StringValue)
	if !ok {
		d.Fail(path, "want a string, got %s", kind(v))

		return ""
	}

	if s.StringValue == "" {
		d.Fail(path, "empty string")
	}

	return s.StringValue
}

// UIntValue decodes v as an integer from 0 to maxSafeInteger. A double is
// accepted when it holds such an integer exactly.
func (d *Decoder) UIntValue(path string, v *commonv1.AnyValue) *wrapperspb.UInt64Value {
	switch value := v.GetValue().(type) {
	case *commonv1.AnyValue_IntValue:
		if value.IntValue < 0 || value.IntValue > maxSafeInteger {
			d.Fail(path, "integer %d out of range", value.IntValue)

			return nil
		}

		return wrapperspb.UInt64(uint64(value.IntValue))
	case *commonv1.AnyValue_DoubleValue:
		f := value.DoubleValue
		if f != math.Trunc(f) || f < 0 || f > maxSafeInteger {
			d.Fail(path, "%v is not an integer in range", f)

			return nil
		}

		return wrapperspb.UInt64(uint64(f))
	default:
		d.Fail(path, "want an integer, got %s", kind(v))

		return nil
	}
}

// Object is an OTLP map with unique keys whose fields are decoded by name.
// Done fails on any field that was not decoded.
type Object struct {
	d      *Decoder
	path   string
	keys   []string
	values map[string]*commonv1.AnyValue
	used   map[string]bool
}

// Decoder returns the decoder the object reports failures to.
func (o *Object) Decoder() *Decoder {
	return o.d
}

// Path returns the path of the field key.
func (o *Object) Path(key string) string {
	if o.path == "" {
		return key
	}

	return o.path + "." + key
}

// Keys returns the object's keys in their original order.
func (o *Object) Keys() []string {
	return o.keys
}

// Has reports whether the object has the field key.
func (o *Object) Has(key string) bool {
	_, ok := o.values[key]

	return ok
}

// Value returns the field key and marks it decoded. A missing required field
// fails; a missing optional field returns nil.
func (o *Object) Value(key string, required bool) *commonv1.AnyValue {
	v, ok := o.values[key]
	if !ok {
		if required {
			o.d.Fail(o.Path(key), "required field is missing")
		}

		return nil
	}

	o.used[key] = true

	return v
}

// String decodes the field key as a non-empty string, or "" when an
// optional field is absent.
func (o *Object) String(key string, required bool) string {
	v := o.Value(key, required)
	if v == nil {
		return ""
	}

	return o.d.StringValue(o.Path(key), v)
}

// Enum decodes the field key as one of allowed, or "" when an optional field
// is absent.
func (o *Object) Enum(key string, required bool, allowed ...string) string {
	s := o.String(key, required)
	if s == "" {
		return ""
	}

	for _, a := range allowed {
		if s == a {
			return s
		}
	}

	o.d.Fail(o.Path(key), "%q is not one of %v", s, allowed)

	return ""
}

// Match decodes the field key as a string matching pattern, or "" when an
// optional field is absent.
func (o *Object) Match(key string, required bool, pattern *regexp.Regexp) string {
	s := o.String(key, required)
	if s != "" && !pattern.MatchString(s) {
		o.d.Fail(o.Path(key), "%q does not match %s", s, pattern)

		return ""
	}

	return s
}

// UInt decodes the field key as an integer from min to maxSafeInteger, or nil
// when an optional field is absent.
func (o *Object) UInt(key string, required bool, minimum uint64) *wrapperspb.UInt64Value {
	v := o.Value(key, required)
	if v == nil {
		return nil
	}

	n := o.d.UIntValue(o.Path(key), v)
	if n != nil && n.GetValue() < minimum {
		o.d.Fail(o.Path(key), "%d is below %d", n.GetValue(), minimum)

		return nil
	}

	return n
}

// Decimal decodes the field key as an unsigned decimal string of up to 19
// digits without leading zeros, such as nanoseconds, or nil when an optional
// field is absent.
func (o *Object) Decimal(key string, required bool) *wrapperspb.UInt64Value {
	s := o.Match(key, required, decimalPattern)
	if s == "" {
		return nil
	}

	n, err := strconv.ParseUint(s, 10, 64)
	if err != nil {
		o.d.Fail(o.Path(key), "%v", err)

		return nil
	}

	return wrapperspb.UInt64(n)
}

// UnixNano decodes the field key like Decimal, as UTC nanoseconds since the
// Unix epoch, failing beyond 2262-04-11 (the int64 range of Go times and of
// ClickHouse DateTime64(9)).
func (o *Object) UnixNano(key string, required bool) *wrapperspb.UInt64Value {
	n := o.Decimal(key, required)
	if n != nil && n.GetValue() > math.MaxInt64 {
		o.d.Fail(o.Path(key), "%d is beyond the nanosecond time range", n.GetValue())

		return nil
	}

	return n
}

// Bool decodes the required field key as a boolean.
func (o *Object) Bool(key string) bool {
	v := o.Value(key, true)
	if v == nil {
		return false
	}

	b, ok := v.GetValue().(*commonv1.AnyValue_BoolValue)
	if !ok {
		o.d.Fail(o.Path(key), "want a boolean, got %s", kind(v))

		return false
	}

	return b.BoolValue
}

// Object decodes the field key as a map, or nil when an optional field is
// absent.
func (o *Object) Object(key string, required bool) *Object {
	v := o.Value(key, required)
	if v == nil {
		return nil
	}

	return o.d.ObjectValue(o.Path(key), v)
}

// List decodes the field key as an array. present is false when an optional
// field is absent.
func (o *Object) List(key string, required bool) (values []*commonv1.AnyValue, present bool) {
	v := o.Value(key, required)
	if v == nil {
		return nil, false
	}

	array, ok := v.GetValue().(*commonv1.AnyValue_ArrayValue)
	if !ok {
		o.d.Fail(o.Path(key), "want an array, got %s", kind(v))

		return nil, true
	}

	return array.ArrayValue.GetValues(), true
}

// Done fails on the first field that was not decoded.
func (o *Object) Done() {
	for _, key := range o.keys {
		if !o.used[key] {
			o.d.Fail(o.Path(key), "unknown field")

			return
		}
	}
}

func kind(v *commonv1.AnyValue) string {
	switch v.GetValue().(type) {
	case *commonv1.AnyValue_StringValue:
		return "string"
	case *commonv1.AnyValue_BoolValue:
		return "boolean"
	case *commonv1.AnyValue_IntValue:
		return "integer"
	case *commonv1.AnyValue_DoubleValue:
		return "double"
	case *commonv1.AnyValue_ArrayValue:
		return "array"
	case *commonv1.AnyValue_KvlistValue:
		return "map"
	case *commonv1.AnyValue_BytesValue:
		return "bytes"
	default:
		return "empty value"
	}
}
