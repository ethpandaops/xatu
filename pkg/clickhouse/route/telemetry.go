package route

import (
	"fmt"
	"math"
	"strings"
	"time"

	"github.com/ClickHouse/ch-go/proto"
	gproto "google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

// TelemetryPayload is the payload of a client telemetry event received over
// OTLP, which carries the shared telemetry envelope.
type TelemetryPayload interface {
	gproto.Message
	GetEnvelope() *telemetry.Envelope
}

// ValidateTelemetry rejects a telemetry event without a date_time or an
// envelope identity, or with any *unix_ns field beyond the DateTime64(9)
// range, before a route appends any column.
func ValidateTelemetry(event *xatu.DecoratedEvent, p TelemetryPayload) error {
	if event.GetEvent().GetDateTime() == nil {
		return fmt.Errorf("event without date_time: %w", ErrInvalidEvent)
	}

	if p.GetEnvelope().GetProcessId() == "" || p.GetEnvelope().GetEventSeq() == nil {
		return fmt.Errorf("%s without its telemetry envelope: %w", event.GetEvent().GetName(), ErrInvalidEvent)
	}

	if err := checkUnixNanos(p.ProtoReflect()); err != nil {
		return fmt.Errorf("%s: %w: %w", event.GetEvent().GetName(), err, ErrInvalidEvent)
	}

	return nil
}

func checkUnixNanos(m protoreflect.Message) error {
	var err error

	m.Range(func(fd protoreflect.FieldDescriptor, v protoreflect.Value) bool {
		switch {
		case fd.Kind() != protoreflect.MessageKind:
		case fd.IsList():
			for i := 0; i < v.List().Len() && err == nil; i++ {
				err = checkUnixNanos(v.List().Get(i).Message())
			}
		case fd.Message().FullName() == "google.protobuf.UInt64Value":
			if strings.HasSuffix(string(fd.Name()), "unix_ns") && v.Message().Get(fd.Message().Fields().ByName("value")).Uint() > math.MaxInt64 {
				err = fmt.Errorf("%s is beyond the DateTime64(9) range", fd.Name())
			}
		default:
			err = checkUnixNanos(v.Message())
		}

		return err == nil
	})

	return err
}

// TelemetryTime converts UTC nanoseconds since the Unix epoch from a payload
// that passed ValidateTelemetry.
func TelemetryTime(ns *wrapperspb.UInt64Value) time.Time {
	return time.Unix(0, int64(ns.GetValue())).UTC() //nolint:gosec // ValidateTelemetry rejects values beyond int64
}

// AppendTelemetryEnvelope appends the shared envelope columns every telemetry
// table carries.
func AppendTelemetryEnvelope(e *telemetry.Envelope, node, service, process *proto.ColStr, seq *proto.ColUInt64, contextID, mode, version *proto.ColStr) {
	node.Append(e.GetNodeId())
	service.Append(e.GetServiceName())
	process.Append(e.GetProcessId())
	seq.Append(e.GetEventSeq().GetValue())
	contextID.Append(e.GetContextId())
	mode.Append(e.GetMode())
	version.Append(e.GetSchemaVersion())
}
