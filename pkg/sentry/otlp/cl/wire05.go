package cl

import (
	"slices"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

const (
	notReached = "not_reached"
	resolved   = "resolved"
	rejected   = "rejected"
	failed     = "failed"
	decodeErr  = "decode_error"
)

var (
	openOutcomes       = []string{unknown, "pending"}
	unresolvedOutcomes = []string{unknown, "pending", notReached}
	processFailed05    = []string{rejected, decodeErr, errorOutcome, "dropped"}
)

func observedPoint(o *otlp.Object, r *otlp.Record, key string) *cl.Point {
	p := point(o, r, key)
	if m := p.GetMissing(); m != "" && m != notExposed {
		o.Decoder().Fail(o.Path(key), "want a time or not_exposed, got %s", m)
	}

	return p
}

func closedAt(o *otlp.Object, r *otlp.Record) *cl.Closed {
	c := o.Object("closed", true)
	if c == nil {
		return nil
	}

	result := &cl.Closed{At: timeOf(c, r, "at"), Cause: c.Enum("cause", true, resolved, "expired", "interrupted")}
	c.Done()
	occurredAt(o, r, result.GetAt())

	return result
}

func admission(o *otlp.Object, r *otlp.Record) *cl.Admission {
	a := o.Object("admission", true)
	if a == nil {
		return nil
	}

	result := &cl.Admission{Outcome: a.Enum("outcome", true, accepted, rejected, unknown, "pending", notReached, notApplicable)}

	switch result.GetOutcome() {
	case accepted:
		result.At = observedPoint(a, r, "at")
	case rejected:
		result.At = observedPoint(a, r, "at")
		result.Reason = a.Enum("reason", true, "queue_full", "shutdown", "other")
	}

	a.Done()

	return result
}

func publicationResult(o *otlp.Object, r *otlp.Record) *cl.PublicationResult {
	p := o.Object("result", true)
	if p == nil {
		return nil
	}

	result := &cl.PublicationResult{Outcome: p.Enum("outcome", true, accepted, "duplicate_suppressed", cancelled, failed, "pending", unknown)}
	if result.GetOutcome() == "" || slices.Contains(openOutcomes, result.GetOutcome()) {
		p.Done()

		return result
	}

	result.At = observedPoint(p, r, "at")

	switch result.GetOutcome() {
	case accepted:
		result.Stage = p.Enum("stage", true, "network")
		result.Reason = p.Enum("reason", false, reasonNone, "accepted_zero_recipients")
	case "duplicate_suppressed":
		result.Stage = p.Enum("stage", true, "local", "network")
		result.Reason = p.Enum("reason", true, "duplicate")
	case cancelled:
		result.Stage = p.Enum("stage", true, "local", "network")
		result.Reason = p.Enum("reason", true, cancelled)
	case failed:
		result.Stage = p.Enum("stage", true, "local", "network")
		result.Reason = p.Enum("reason", true, "queue_full", "encode_error", "no_peers", "invalid", "timeout", "other", "shutdown")
	}

	p.Done()

	return result
}

func objectPublication(o *otlp.Object, r *otlp.Record) *cl.ObjectPublication {
	p := &cl.ObjectPublication{
		Envelope:      r.Envelope,
		PublicationId: localID(o, r, "publication"),
		ObjectKind:    o.Enum("object_kind", true, objectKinds...),
		Role:          o.Enum("role", true, roles...),
		Handoff:       observedPoint(o, r, "handoff"),
		Invoked:       point(o, r, "invoked"),
		Result:        publicationResult(o, r),
		Closed:        closedAt(o, r),
	}
	p.Object = object(o, p.GetObjectKind())
	p.Message = message(o)
	p.OriginBasis, p.OriginReference = publicationOrigin(o, p.GetObject(), p.GetRole())

	check := o.Decoder()
	result := p.GetResult()

	switch result.GetStage() {
	case "local":
		if p.GetInvoked().GetMissing() != notReached {
			check.Fail(o.Path("invoked"), "a local result is decided before invocation")
		}
	case "network":
		if m := p.GetInvoked().GetMissing(); m != "" && m != notExposed {
			check.Fail(o.Path("invoked"), "a network result has an invocation time or not_exposed")
		}
	}

	if cause := p.GetClosed().GetCause(); cause != "" && result.GetOutcome() != "" && (result.GetStage() == "") == (cause == resolved) {
		check.Fail(o.Path("closed.cause"), "resolved exactly when the result is known")
	}

	ordered(o, p.GetClosed().GetAt(), p.GetHandoff().GetTime(), p.GetInvoked().GetTime(), result.GetAt().GetTime())

	return p
}

func objectProcessed05(o *otlp.Object, r *otlp.Record) *cl.ObjectProcessed {
	p := &cl.ObjectProcessed{
		Envelope:           r.Envelope,
		AttemptId:          localID(o, r, "attempt"),
		ObjectKind:         o.Enum("object_kind", true, objectKinds...),
		Submitted:          point(o, r, "submitted"),
		Admission:          admission(o, r),
		DecodeStarted:      point(o, r, "decode_started"),
		DecodeFinished:     point(o, r, "decode_finished"),
		ValidationStarted:  point(o, r, "validation_started"),
		ValidationFinished: point(o, r, "validation_finished"),
		Outcome:            o.Enum("outcome", true, append([]string{accepted, "ignored", "deferred", cancelled}, append(processFailed05, unresolvedOutcomes...)...)...),
		Reason:             o.Enum("reason", true, reasonNone, "duplicate", "unknown_parent", "invalid", "queue_full", decodeErr, "timeout", cancelled, "other"),
		Closed:             closedAt(o, r),
	}
	p.ReceiptId, p.ReceiptMissing = receiptRef(o, r)
	p.Object = object(o, p.GetObjectKind())
	p.Message = message(o)

	if gaps := o.Object("readiness_gaps", false); gaps != nil {
		p.ImportGap = gaps.Enum("import", false, pointMissing...)
		p.DataAvailabilityGap = gaps.Enum("data_availability", false, pointMissing...)
		p.ExecutionGap = gaps.Enum("execution", false, pointMissing...)

		if len(gaps.Keys()) == 0 {
			gaps.Decoder().Fail(o.Path("readiness_gaps"), "needs at least one gap")
		}

		gaps.Done()

		if p.GetObjectKind() == beaconBlock && (p.GetDataAvailabilityGap() != "" && p.GetDataAvailabilityGap() != notApplicable || p.GetExecutionGap() != "" && p.GetExecutionGap() != notApplicable) {
			gaps.Decoder().Fail(o.Path("readiness_gaps"), "data availability and execution are not applicable to blocks")
		}
	}

	checkProcessed05(o, p)

	closed, validationStarted, validationFinished := p.GetClosed().GetAt(), p.GetValidationStarted().GetTime(), p.GetValidationFinished().GetTime()
	ordered(o, closed, p.GetSubmitted().GetTime(), p.GetAdmission().GetAt().GetTime(), validationStarted, validationFinished)

	decodeStarted, decodeFinished := p.GetDecodeStarted().GetTime(), p.GetDecodeFinished().GetTime()
	if p.GetOutcome() == decodeErr {
		// Any validation on a failed decode began on serialized data.
		ordered(o, closed, validationStarted, decodeStarted, decodeFinished, validationFinished)
	} else {
		ordered(o, closed, decodeStarted, decodeFinished, validationFinished)
	}

	return p
}

func receiptRef(o *otlp.Object, r *otlp.Record) (id, missing string) {
	ref := o.Object("receipt", true)
	if ref == nil {
		return "", ""
	}

	if ref.Has(missingKey) {
		missing = ref.Enum(missingKey, true, notExposed)
	} else {
		localProcess(ref, r)
		id = ref.String("id", true)
	}

	ref.Done()

	return id, missing
}

func checkProcessed05(o *otlp.Object, p *cl.ObjectProcessed) {
	check := o.Decoder()
	fail := func(key, format string, args ...any) { check.Fail(o.Path(key), format, args...) }
	outcome := p.GetOutcome()
	admitted := p.GetAdmission().GetOutcome()
	timed := func(pt *cl.Point) bool { return pt.GetTime() != nil || pt.GetMissing() == notExposed }

	switch {
	case outcome == accepted:
		if p.GetObject().GetMissing() != "" {
			fail("object", "an accepted object must be decoded")
		}

		if !timed(p.GetValidationStarted()) || !timed(p.GetValidationFinished()) {
			fail("outcome", "an accepted attempt has validation times or not_exposed")
		}

		requireReason(o, p.GetReason(), reasonNone)
	case outcome == decodeErr:
		checkDecodeFailure05(o, p)
	case slices.Contains(unresolvedOutcomes, outcome):
		if p.GetValidationFinished().GetTime() != nil {
			fail("validation_finished", "an unresolved decision has no finish time")
		}

		requireReason(o, p.GetReason(), reasonNone)
	}

	if (slices.Contains(processFailed05, outcome) || outcome == cancelled) && p.GetReason() == reasonNone {
		fail("reason", "a failed attempt needs a reason")
	}

	checkAdmission05(o, p)

	if cause := p.GetClosed().GetCause(); cause != "" && outcome != "" && slices.Contains(openOutcomes, outcome) == (cause == resolved) {
		fail("closed.cause", "resolved exactly when the decision is known")
	}

	executed := outcome == accepted || p.GetValidationStarted().GetTime() != nil || p.GetValidationFinished().GetTime() != nil
	if executed && !slices.Contains([]string{accepted, unknown, notApplicable}, admitted) {
		fail("admission", "executed work was admitted")
	}
}

func checkDecodeFailure05(o *otlp.Object, p *cl.ObjectProcessed) {
	check := o.Decoder()
	if p.GetObject().GetMissing() != notDecoded {
		check.Fail(o.Path("object"), "a decode failure has no decoded object")
	}

	started, finished := p.GetValidationStarted(), p.GetValidationFinished()
	switch started.GetMissing() {
	case notReached:
		if finished.GetMissing() != notReached {
			check.Fail(o.Path("validation_finished"), "validation finished without starting")
		}
	case notApplicable:
		check.Fail(o.Path("validation_started"), "use not_reached if validation did not start")
	default:
		if finished.GetTime() == nil && finished.GetMissing() != notExposed {
			check.Fail(o.Path("validation_finished"), "a decode failure must preserve the started validation operation")
		}
	}
}

func checkAdmission05(o *otlp.Object, p *cl.ObjectProcessed) {
	fail := func(key, format string, args ...any) { o.Decoder().Fail(o.Path(key), format, args...) }
	admitted := p.GetAdmission().GetOutcome()
	submitted := p.GetSubmitted()

	if (admitted == accepted || admitted == rejected) && submitted.GetTime() == nil && submitted.GetMissing() != notExposed {
		fail("submitted", "an admission decision has a submission time or not_exposed")
	}

	if submitted.GetMissing() == notReached && admitted != notReached {
		fail("admission", "an unreached submission has no admission")
	}

	if admitted == rejected && (p.GetOutcome() != notReached || p.GetClosed().GetCause() != resolved || p.GetValidationStarted().GetMissing() != notReached || p.GetValidationFinished().GetMissing() != notReached) {
		fail("admission", "a refused submission resolves without reaching validation")
	}
}

func checkDescriptors05(o *otlp.Object, descriptors []*cl.TrafficDescriptor) {
	complete := map[string]bool{}
	partials := map[string]bool{}

	for _, d := range descriptors {
		if d.GetRepresentation() == "complete_payload" {
			complete[d.GetCategory()] = true

			if d.GetEncoding() != "snappy" && d.GetEncoding() != "uncompressed" {
				o.Decoder().Fail(o.Path("descriptors"), "a complete payload is snappy or uncompressed")
			}

			continue
		}

		partials[d.GetRepresentation()] = true

		if d.GetCategory() != "data_availability" || d.GetEncoding() != "opaque" {
			o.Decoder().Fail(o.Path("descriptors"), "only opaque data availability is partial")
		}
	}

	if len(complete) != len(trafficCategories) {
		o.Decoder().Fail(o.Path("descriptors"), "every category has a complete payload descriptor")
	}

	if len(partials) == 1 {
		o.Decoder().Fail(o.Path("descriptors"), "partial body and metadata are declared together")
	}
}
