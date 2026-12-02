// Package infra converts Brakebear host-network observations. It deliberately
// does not validate joins against previous contexts or reconstruct counters:
// contexts and out-of-order fragments are stored independently for analysis.
package infra

import (
	"encoding/json"
	"fmt"
	"strconv"
	"strings"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

const (
	InfraContext          = "eth.infra.network_context"
	InfraSamples          = "eth.infra.network_samples"
	WindowNS       uint64 = 1_000_000_000
	BucketNS       uint64 = 100_000_000
	statusUnknown         = "unknown"
	statusObserved        = "observed"
	readOK                = "ok"
	sourceClass           = "class"
)

func Converters() []otlp.Converter {
	out := make([]otlp.Converter, 0, 2)
	for _, name := range []string{InfraContext, InfraSamples} {
		out = append(out, otlp.Converter{EventName: name, SchemaVersion: "eth.telemetry/0.3", Convert: convert})
	}

	return out
}
func convert(r *otlp.Record, e *xatu.DecoratedEvent) error {
	data := map[string]any{}
	budget := 100000

	for _, kv := range r.Attributes {
		if !strings.HasPrefix(kv.GetKey(), "eth.infra.network.") {
			return fmt.Errorf("unexpected infra attribute %q", kv.GetKey())
		}

		key := strings.TrimPrefix(kv.GetKey(), "eth.infra.network.")
		if _, exists := data[key]; exists {
			return fmt.Errorf("duplicate attribute %q", key)
		}

		v, err := fromOTLP(kv.GetValue(), 0, &budget)
		if err != nil {
			return err
		}

		data[key] = v
	}

	if version, ok := data["contract_version"].(string); ok && version != "" && version != "brakebear.network/0.1" {
		return fmt.Errorf("%w: Brakebear contract version", otlp.ErrUnsupportedRecord)
	}

	var err error
	if r.EventName == InfraContext {
		err = checkNetworkContext(data)
	} else {
		err = checkNetworkSamples(data)
	}

	if err != nil {
		return fmt.Errorf("brakebear payload: %w", err)
	}

	limit := 256 << 10
	if r.EventName == InfraContext {
		limit = 512 << 10
	}

	normalized, err := json.Marshal(data)
	if err != nil {
		return err
	}

	if len(normalized) > limit {
		return fmt.Errorf("brakebear record exceeds size limit")
	}

	var decoder otlp.Decoder

	res := decoder.Object("resource", r.ResourceAttributes)
	hostID := res.String("host.id", true)
	version := res.String("service.version", false)

	if err := decoder.Err(); err != nil {
		return err
	}

	if hostID == "" || r.Envelope.GetNodeId() != "infra/"+hostID || r.Envelope.GetServiceName() != "brakebear-observer" {
		return fmt.Errorf("brakebear source identity mismatch")
	}

	if r.EventName == InfraContext && Text(Obj(data, "host"), "id") != hostID {
		return fmt.Errorf("host.id differs from context host")
	}

	record := map[string]any{"data": data, "event_name": r.EventName, "node_id": r.Envelope.GetNodeId(), "process_id": r.Envelope.GetProcessId(), "timestamp_unix_ns": strconv.FormatInt(r.Time.UnixNano(), 10)}
	if err := validateInfra(record); err != nil {
		return err
	}

	data["resource_host_id"] = hostID
	data["resource_service_version"] = version

	if r.EventName == InfraContext {
		e.Event.Name = xatu.Event_OTEL_INFRA_NETWORK_CONTEXT
		e.Data = &xatu.DecoratedEvent_OtelInfraNetworkContext{OtelInfraNetworkContext: decodeNetworkContext(data, r.Envelope)}
	} else {
		e.Event.Name = xatu.Event_OTEL_INFRA_NETWORK_SAMPLES
		e.Data = &xatu.DecoratedEvent_OtelInfraNetworkSamples{OtelInfraNetworkSamples: decodeNetworkSamples(data, r.Envelope)}
	}

	return nil
}
