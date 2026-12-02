package otlp

import (
	"errors"
	"math"
	"strings"
	"time"

	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	logsv1 "go.opentelemetry.io/proto/otlp/logs/v1"
	resourcev1 "go.opentelemetry.io/proto/otlp/resource/v1"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
)

// ErrUnsupportedRecord allows a converter to ignore an unsupported family contract
// version without classifying it as a malformed record.
var ErrUnsupportedRecord = errors.New("unsupported telemetry contract")

// Attribute names of the shared telemetry envelope.
const (
	AttributeNodeID        = "eth.node.id"
	AttributeServiceName   = "service.name"
	AttributeProcessID     = "service.instance.id"
	AttributeSchemaVersion = "eth.telemetry.schema_version"
	AttributeEventSeq      = "eth.telemetry.event_seq"
	AttributeContextID     = "eth.telemetry.context_id"
	AttributeMode          = "eth.telemetry.mode"

	envelopeAttributePrefix = "eth.telemetry."
)

// Record is one OTLP log record carrying a client telemetry event.
type Record struct {
	// EventName is the LogRecord EventName.
	EventName string
	// Time is the LogRecord timestamp, the source event time.
	Time time.Time
	// Envelope is the event's identity from its resource and eth.telemetry.*
	// attributes.
	Envelope *telemetry.Envelope
	// Attributes are the log attributes outside eth.telemetry.*, which carry
	// the event payload in the family's own namespace.
	Attributes []*commonv1.KeyValue
	// ResourceAttributes retain emitter resource identity for family converters.
	ResourceAttributes []*commonv1.KeyValue
}

func schemaVersion(record *logsv1.LogRecord) string {
	for _, kv := range record.GetAttributes() {
		if kv.GetKey() == AttributeSchemaVersion {
			return kv.GetValue().GetStringValue()
		}
	}

	return ""
}

func newRecord(resource *resourcev1.Resource, record *logsv1.LogRecord) (*Record, error) {
	if body := record.GetBody(); body != nil {
		if _, ok := body.GetValue().(*commonv1.AnyValue_StringValue); !ok {
			return nil, errors.New("body must be absent or a display string")
		}
	}

	ns := record.GetTimeUnixNano()
	if ns == 0 || ns > math.MaxInt64 {
		return nil, errors.New("timestamp is missing or out of range")
	}

	var d Decoder

	res := d.Object("resource", resource.GetAttributes())
	envelope := &telemetry.Envelope{
		NodeId:      res.String(AttributeNodeID, true),
		ServiceName: res.String(AttributeServiceName, true),
		ProcessId:   res.String(AttributeProcessID, true),
	}

	if envelope.GetProcessId() != "" && !IsUUID(envelope.GetProcessId()) {
		d.Fail(res.Path(AttributeProcessID), "%q is not a UUID", envelope.GetProcessId())
	}

	attrs := d.Object("attributes", record.GetAttributes())
	envelope.SchemaVersion = attrs.String(AttributeSchemaVersion, true)
	envelope.EventSeq = attrs.UInt(AttributeEventSeq, true, 0)
	envelope.ContextId = attrs.String(AttributeContextID, true)
	envelope.Mode = attrs.Enum(AttributeMode, true, "production", "experiment", "replay")

	payload := make([]*commonv1.KeyValue, 0, len(record.GetAttributes()))

	for _, kv := range record.GetAttributes() {
		if !strings.HasPrefix(kv.GetKey(), envelopeAttributePrefix) {
			payload = append(payload, kv)
		} else if !attrs.used[kv.GetKey()] {
			d.Fail(attrs.Path(kv.GetKey()), "unknown envelope attribute")
		}
	}

	if err := d.Err(); err != nil {
		return nil, err
	}

	return &Record{
		EventName:          record.GetEventName(),
		Time:               time.Unix(0, int64(ns)).UTC(),
		Envelope:           envelope,
		Attributes:         payload,
		ResourceAttributes: resource.GetAttributes(),
	}, nil
}
