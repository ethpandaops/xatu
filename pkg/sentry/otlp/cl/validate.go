package cl

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"reflect"
	"strconv"
	"strings"

	clproto "github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func object(m map[string]any, key string) map[string]any {
	v, _ := m[key].(map[string]any)

	return v
}
func text(m map[string]any, key string) string {
	v, _ := m[key].(string)

	return v
}
func number(m map[string]any, key string) uint64 {
	v, _ := strconv.ParseUint(text(m, key), 10, 64)

	return v
}
func observed(p map[string]any) bool {
	_, ok := p["mono_ns"]

	return ok
}

// Validate applies the pinned JSON schema and locally observable clock/identity
// invariants. Cross-record joins remain a separate reconciliation step: export
// can reorder/drop context and receipts without making later records malformed.
func Validate(r map[string]any) error {
	s, err := schema()
	if err != nil {
		return fmt.Errorf("compile CL schema: %w", err)
	}

	if err = s.Validate(r); err != nil {
		return fmt.Errorf("CL schema: %w", err)
	}

	if number(r, "timestamp_unix_ns") > math.MaxInt64 {
		return errors.New("CL source timestamp exceeds DateTime64(9) range")
	}

	d := object(r, "data")
	pid := text(r, "process_id")

	name := text(r, "event_name")
	if name == eventContext {
		return validateContext(d, pid)
	}

	for _, key := range []string{"publication", attemptField, receiptField, "stage_id", "related_receipt", relatedAttemptField} {
		if ref := object(d, key); ref != nil && text(ref, "process_id") != "" && text(ref, "process_id") != pid {
			return errors.New("cross-process local CL reference")
		}
	}

	if name == eventReceived && text(d, "source") == "replay" && text(r, "mode") != "replay" {
		return errors.New("replay CL delivery requires replay mode")
	}

	obj := object(d, "object")
	if text(obj, "kind") != "" && text(obj, "kind") != text(d, "object_kind") {
		return errors.New("CL object kind mismatch")
	}

	if index, ok := obj["builder_index"]; ok {
		str, _ := index.(string)
		if _, err := strconv.ParseUint(str, 10, 64); err != nil {
			return errors.New("CL builder index exceeds uint64")
		}
	}

	if err := validateTiming(r, d, pid, name); err != nil {
		return err
	}

	if name == eventPublished {
		if text(obj, "missing") == "not_decoded" {
			return errors.New("CL publication already has signed object")
		}

		if text(d, "role") != "originator" && text(object(d, "origin"), "basis") != "unknown" {
			return errors.New("non-originator claims origin evidence")
		}
	}

	if name == eventProcessed {
		return validateReadiness(d, obj)
	}

	return nil
}

// Payload returns the CL payload and the exact registered name for this event.
func Payload(event *xatu.DecoratedEvent) (payload *clproto.Record, name string) {
	switch event.GetEvent().GetName() {
	case xatu.Event_OTEL_CL_CONTEXT:
		return event.GetOtelClContext(), Names[0]
	case xatu.Event_OTEL_CL_OBJECT_PUBLISHED:
		return event.GetOtelClObjectPublished(), Names[1]
	case xatu.Event_OTEL_CL_OBJECT_RECEIVED:
		return event.GetOtelClObjectReceived(), Names[2]
	case xatu.Event_OTEL_CL_OBJECT_PROCESSED:
		return event.GetOtelClObjectProcessed(), Names[3]
	case xatu.Event_OTEL_CL_OBJECT_STAGE:
		return event.GetOtelClObjectStage(), eventStage
	default:
		return nil, ""
	}
}

// DecodeEvent revalidates canonical source data at the server/storage boundary,
// including agreement with the typed envelope and event timestamp. This keeps
// alternate DecoratedEvent producers from bypassing OTLP validation.
func DecodeEvent(event *xatu.DecoratedEvent) (map[string]any, error) {
	payload, name := Payload(event)
	if payload == nil {
		return nil, errors.New("missing CL payload")
	}

	if payload.GetEnvelope().GetEventSeq() == nil {
		return nil, errors.New("missing CL event sequence")
	}

	if err := event.GetEvent().GetDateTime().CheckValid(); err != nil {
		return nil, err
	}

	var record map[string]any

	decoder := json.NewDecoder(strings.NewReader(payload.GetCanonicalRecordJson()))
	decoder.UseNumber()

	if err := decoder.Decode(&record); err != nil {
		return nil, err
	}

	canonical, err := json.Marshal(record)
	if err != nil {
		return nil, err
	}

	if !bytes.Equal(canonical, []byte(payload.GetCanonicalRecordJson())) {
		return nil, errors.New("noncanonical CL record JSON")
	}

	if err := Validate(record); err != nil {
		return nil, err
	}

	expected := Normalized(name, strconv.FormatInt(event.GetEvent().GetDateTime().AsTime().UnixNano(), 10), payload.GetEnvelope(), object(record, "data"))
	if !reflect.DeepEqual(record, expected) {
		return nil, errors.New("CL record identity/time disagrees with decorated event")
	}

	return record, nil
}

func validateContext(d map[string]any, pid string) error {
	clock := object(d, "clock")
	if text(clock, "source_process_id") != pid {
		return errors.New("CL source clock differs from emitter")
	}

	if number(clock, "wall_resolution_ns") == 0 || number(clock, "monotonic_resolution_ns") == 0 || number(object(d, "chain"), "slot_duration_ns") == 0 {
		return errors.New("nonpositive CL clock resolution/slot duration")
	}

	seen := map[string]bool{}

	coverage, _ := d["coverage"].([]any)
	for _, value := range coverage {
		c, _ := value.(map[string]any)

		kind := text(c, "object_kind")
		if seen[kind] {
			return errors.New("duplicate CL coverage kind")
		}

		seen[kind] = true
	}

	return nil
}

func validateTiming(r, d map[string]any, pid, name string) error {
	terminal := object(d, terminalField)
	if terminal == nil {
		terminal = object(d, "received")
	}

	if terminal == nil {
		terminal = object(d, "observed")
	}
	if text(r, "timestamp_unix_ns") != text(terminal, "unix_ns") {
		return errors.New("CL event timestamp differs from occurrence")
	}

	points := []map[string]any{}

	for _, v := range d {
		if p, ok := v.(map[string]any); ok && observed(p) {
			points = append(points, p)
		}
	}

	for _, v := range object(d, "readiness") {
		if p, ok := v.(map[string]any); ok && observed(p) {
			points = append(points, p)
		}
	}

	for _, p := range points {
		if number(p, "unix_ns") > math.MaxInt64 {
			return errors.New("CL point timestamp exceeds DateTime64(9) range")
		}

		if text(p, "process_id") != pid {
			return errors.New("mixed CL source clock origins")
		}

		if number(p, "mono_ns") > number(terminal, "mono_ns") {
			return errors.New("CL point after terminal")
		}
	}

	order := []string{admittedField, "decode_started", "decode_finished", "validation_started", "validation_finished", terminalField}
	if name == eventPublished {
		order = []string{"handoff", "invoked", "returned", terminalField}
	}

	var previous uint64

	for _, key := range order {
		p := object(d, key)
		if observed(p) {
			current := number(p, "mono_ns")
			if current < previous {
				return errors.New("reversed CL monotonic boundaries")
			}

			previous = current
		}
	}

	return nil
}

func validateReadiness(d, obj map[string]any) error {
	ready := object(d, "readiness")
	if text(d, "object_kind") == "beacon_block" && (text(object(ready, "payload_available"), "missing") != notApplicable || text(object(ready, "execution_validated"), "missing") != notApplicable || text(ready, "execution_status") != notApplicable) {
		return errors.New("block cannot claim envelope availability/EL result")
	}

	status := text(ready, "execution_status")

	hasStatus := status == validOutcome || status == invalidOutcome || status == "syncing" || status == "accepted"
	if hasStatus != observed(object(ready, "execution_validated")) {
		return errors.New("EL status/response timestamp mismatch")
	}

	if text(d, "outcome") == "decode_error" {
		if text(obj, "missing") != "not_decoded" || observed(object(d, "validation_started")) || observed(object(d, "validation_finished")) {
			return errors.New("decode error claims decoded object/validation")
		}
	}

	return nil
}
