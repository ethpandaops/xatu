// Package traffic ingests the independently enabled client bandwidth and
// Brakebear infrastructure families. It never adjusts source clocks or infers
// unavailable samples. Context-dependent validation runs on bounded exports.
package traffic

import (
	"bytes"
	_ "embed"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"reflect"
	"strconv"
	"strings"
	"sync"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	trafficproto "github.com/ethpandaops/xatu/pkg/proto/telemetry/traffic"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	"github.com/santhosh-tekuri/jsonschema/v6"
	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
)

const (
	directionTX             = "tx"
	directionRX             = "rx"
	statusObserved          = "observed"
	statusUnknown           = "unknown"
	readOK                  = "ok"
	sourceClass             = "class"
	notExposed              = "not_exposed"
	SchemaVersion           = "eth.telemetry/0.3"
	BandwidthContext        = "eth.cl.traffic_context"
	BandwidthSamples        = "eth.cl.traffic"
	InfraContext            = "eth.infra.network_context"
	InfraSamples            = "eth.infra.network_samples"
	WindowNS         uint64 = 1000000000
	BucketNS         uint64 = 100000000
)

var Names = []string{BandwidthContext, BandwidthSamples, InfraContext, InfraSamples}

//go:embed bandwidth.schema.json
var bandwidthSchema []byte

//go:embed infra.schema.json
var infraSchema []byte
var schemaOnce sync.Once
var schemas [2]*jsonschema.Schema
var errSchema error

func schema(infra bool) (*jsonschema.Schema, error) {
	schemaOnce.Do(func() {
		for i, raw := range [][]byte{bandwidthSchema, infraSchema} {
			doc, err := jsonschema.UnmarshalJSON(bytes.NewReader(raw))
			if err != nil {
				errSchema = err

				return
			}

			c := jsonschema.NewCompiler()
			c.AssertFormat()

			name := fmt.Sprintf("https://xatu.local/traffic-%d.json", i)
			if err = c.AddResource(name, doc); err != nil {
				errSchema = err

				return
			}

			schemas[i], err = c.Compile(name)
			if err != nil {
				errSchema = err

				return
			}
		}
	})

	i := 0
	if infra {
		i = 1
	}

	return schemas[i], errSchema
}
func IsInfra(name string) bool { return name == InfraContext || name == InfraSamples }
func Normalized(name, timestamp string, e *telemetry.Envelope, data map[string]any) map[string]any {
	return map[string]any{"event_name": name, "timestamp_unix_ns": timestamp, "schema_version": e.GetSchemaVersion(), "node_id": e.GetNodeId(), "service_name": e.GetServiceName(), "process_id": e.GetProcessId(), "event_seq": json.Number(strconv.FormatUint(e.GetEventSeq().GetValue(), 10)), "context_id": e.GetContextId(), "mode": e.GetMode(), "data": data}
}

// Converters returns exact event registrations. No prefix wildcard can swallow
// unknown families; Xatu's existing unsupported-record diagnostics still apply.
func Converters() []otlp.Converter {
	out := make([]otlp.Converter, 0, len(Names))
	for _, name := range Names {
		out = append(out, otlp.Converter{EventName: name, SchemaVersion: SchemaVersion, Convert: convert})
	}

	return out
}
func convert(r *otlp.Record, e *xatu.DecoratedEvent) error {
	prefix := "eth.cl.traffic."
	if IsInfra(r.EventName) {
		prefix = "eth.infra.network."
	}

	data := map[string]any{}
	budget := 100000

	for _, kv := range r.Attributes {
		key, ok := strings.CutPrefix(kv.GetKey(), prefix)
		if !ok {
			if strings.HasPrefix(kv.GetKey(), "eth.") || strings.HasPrefix(kv.GetKey(), "pq.") || kv.GetKey() == "error.type" {
				return fmt.Errorf("foreign payload attribute %s", kv.GetKey())
			}

			continue
		}

		if _, exists := data[key]; exists {
			return errors.New("duplicate traffic attribute")
		}

		v, err := fromOTLP(kv.GetValue(), 0, &budget)
		if err != nil {
			return err
		}

		data[key] = v
	}

	if version := Text(data, "contract_version"); IsInfra(r.EventName) && version != "" && version != "brakebear.network/0.1" {
		return otlp.ErrUnsupportedRecord
	}

	record := Normalized(r.EventName, strconv.FormatInt(r.Time.UnixNano(), 10), r.Envelope, data)
	if err := Validate(record); err != nil {
		return err
	}

	var host string

	for _, kv := range r.ResourceAttributes {
		if kv.GetKey() == "host.id" {
			v, ok := kv.GetValue().GetValue().(*commonv1.AnyValue_StringValue)
			if !ok {
				return errors.New("host.id must be string")
			}

			host = v.StringValue
		}
	}

	if IsInfra(r.EventName) {
		if host == "" || r.Envelope.GetNodeId() != "infra/"+host {
			return errors.New("infra resource host.id/node identity mismatch")
		}
	}

	raw, err := json.Marshal(record)
	if err != nil {
		return err
	}

	resources, err := fromOTLP(&commonv1.AnyValue{Value: &commonv1.AnyValue_KvlistValue{KvlistValue: &commonv1.KeyValueList{Values: r.ResourceAttributes}}}, 0, &budget)
	if err != nil {
		return err
	}

	resourceJSON, err := json.Marshal(resources)
	if err != nil {
		return err
	}

	if len(resourceJSON) > 32<<10 {
		return errors.New("source resources exceed32KiB")
	}

	p := &trafficproto.Record{Envelope: r.Envelope, CanonicalRecordJson: string(raw), HostId: host, SourceResourceJson: string(resourceJSON)}
	switch r.EventName {
	case BandwidthContext:
		e.Event.Name = xatu.Event_OTEL_CL_TRAFFIC_CONTEXT
		e.Data = &xatu.DecoratedEvent_OtelClTrafficContext{OtelClTrafficContext: p}
	case BandwidthSamples:
		e.Event.Name = xatu.Event_OTEL_CL_TRAFFIC
		e.Data = &xatu.DecoratedEvent_OtelClTraffic{OtelClTraffic: p}
	case InfraContext:
		e.Event.Name = xatu.Event_OTEL_INFRA_NETWORK_CONTEXT
		e.Data = &xatu.DecoratedEvent_OtelInfraNetworkContext{OtelInfraNetworkContext: p}
	case InfraSamples:
		e.Event.Name = xatu.Event_OTEL_INFRA_NETWORK_SAMPLES
		e.Data = &xatu.DecoratedEvent_OtelInfraNetworkSamples{OtelInfraNetworkSamples: p}
	default:
		return errors.New("unregistered traffic event")
	}

	return nil
}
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
func Payload(e *xatu.DecoratedEvent) (record *trafficproto.Record, name string) {
	switch e.GetEvent().GetName() {
	case xatu.Event_OTEL_CL_TRAFFIC_CONTEXT:
		return e.GetOtelClTrafficContext(), BandwidthContext
	case xatu.Event_OTEL_CL_TRAFFIC:
		return e.GetOtelClTraffic(), BandwidthSamples
	case xatu.Event_OTEL_INFRA_NETWORK_CONTEXT:
		return e.GetOtelInfraNetworkContext(), InfraContext
	case xatu.Event_OTEL_INFRA_NETWORK_SAMPLES:
		return e.GetOtelInfraNetworkSamples(), InfraSamples
	default:
		return nil, ""
	}
}

// DecodeEvent revalidates records supplied through other decorated-event paths.
func DecodeEvent(e *xatu.DecoratedEvent) (map[string]any, error) {
	p, name := Payload(e)
	if p == nil || p.GetEnvelope().GetEventSeq() == nil {
		return nil, errors.New("missing traffic payload/envelope")
	}

	if len(p.GetCanonicalRecordJson()) > 512<<10 {
		return nil, errors.New("traffic record size limit")
	}

	if err := e.GetEvent().GetDateTime().CheckValid(); err != nil {
		return nil, err
	}

	r, err := DecodeJSON([]byte(p.GetCanonicalRecordJson()))
	if err != nil {
		return nil, err
	}

	raw, err := json.Marshal(r)
	if err != nil {
		return nil, err
	}

	if string(raw) != p.GetCanonicalRecordJson() {
		return nil, errors.New("noncanonical source JSON")
	}

	if validationErr := Validate(r); validationErr != nil {
		return nil, validationErr
	}

	expected := Normalized(name, strconv.FormatInt(e.GetEvent().GetDateTime().AsTime().UnixNano(), 10), p.GetEnvelope(), Obj(r, "data"))
	if !reflect.DeepEqual(r, expected) {
		return nil, errors.New("source record/decorated identity or timestamp mismatch")
	}

	if IsInfra(name) && (p.GetHostId() == "" || Text(r, "node_id") != "infra/"+p.GetHostId()) {
		return nil, errors.New("infra source host mismatch")
	}

	resources, err := DecodeJSON([]byte(p.GetSourceResourceJson()))
	if err != nil {
		return nil, fmt.Errorf("source resources: %w", err)
	}

	canonicalResources, _ := json.Marshal(resources)
	if string(canonicalResources) != p.GetSourceResourceJson() || len(canonicalResources) > 32<<10 {
		return nil, errors.New("source resources canonical/size")
	}

	for key, want := range map[string]string{"eth.node.id": p.GetEnvelope().GetNodeId(), "service.name": p.GetEnvelope().GetServiceName(), "service.instance.id": p.GetEnvelope().GetProcessId(), "host.id": p.GetHostId()} {
		if Text(resources, key) != want {
			return nil, errors.New("source resource identity mismatch")
		}
	}

	return r, nil
}
func DecodeJSON(raw []byte) (map[string]any, error) {
	if len(raw) > 512<<10 {
		return nil, errors.New("traffic record too large")
	}

	var r map[string]any

	d := json.NewDecoder(bytes.NewReader(raw))
	d.UseNumber()

	if err := d.Decode(&r); err != nil {
		return nil, err
	}

	var extra any
	if err := d.Decode(&extra); err != io.EOF {
		return nil, errors.New("trailing JSON input")
	}

	return r, nil
}
func Obj(m map[string]any, key string) map[string]any {
	v, _ := m[key].(map[string]any)

	return v
}
func Text(m map[string]any, key string) string {
	v, _ := m[key].(string)

	return v
}
func List(m map[string]any, key string) []any {
	v, _ := m[key].([]any)

	return v
}
func Map(v any) map[string]any {
	m, _ := v.(map[string]any)

	return m
}
func Num(m map[string]any, key string) uint64 {
	n, _ := Uint(m[key])

	return n
}
func Uint(v any) (uint64, error) {
	switch v := v.(type) {
	case string:
		return strconv.ParseUint(v, 10, 64)
	case json.Number:
		return strconv.ParseUint(v.String(), 10, 64)
	default:
		return 0, errors.New("not unsigned integer")
	}
}
func Validate(r map[string]any) error {
	name := Text(r, "event_name")
	infra := IsInfra(name)

	s, err := schema(infra)
	if err != nil {
		return err
	}

	if err = s.Validate(r); err != nil {
		return fmt.Errorf("traffic schema: %w", err)
	}

	raw, err := json.Marshal(r)
	if err != nil {
		return err
	}

	limit := 256 << 10
	if name == InfraContext {
		limit = 512 << 10
	}

	if len(raw) > limit {
		return errors.New("traffic record size limit")
	}

	if Num(r, "timestamp_unix_ns") > math.MaxInt64 {
		return errors.New("timestamp exceeds DateTime64(9)")
	}

	if err := validateNanoseconds(r); err != nil {
		return err
	}

	if infra {
		return validateInfra(r)
	}

	return validateBandwidth(r)
}

// Schemas intentionally express decimals as strings. Enforce int64 range at
// every nanosecond field before arithmetic, including nested configuration.
func validateNanoseconds(v any) error {
	switch x := v.(type) {
	case map[string]any:
		for k, v := range x {
			if strings.HasSuffix(k, "_ns") {
				if s, ok := v.(string); ok {
					n, err := strconv.ParseUint(s, 10, 64)
					if err != nil || n > math.MaxInt64 {
						return fmt.Errorf("%s exceeds nanosecond range", k)
					}
				}
			}

			if err := validateNanoseconds(v); err != nil {
				return err
			}
		}
	case []any:
		for _, v := range x {
			if err := validateNanoseconds(v); err != nil {
				return err
			}
		}
	}

	return nil
}
