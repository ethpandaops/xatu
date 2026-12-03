package cl

import (
	"math"
	"regexp"
	"slices"
	"strconv"

	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

const (
	missingKey    = "missing"
	notExposed    = "not_exposed"
	notApplicable = "not_applicable"
	notDecoded    = "not_decoded"
	beaconBlock   = "beacon_block"
	envelope      = "execution_payload_envelope"
	reasonNone    = "none"
	unknown       = "unknown"
	replay        = "replay"
	originator    = "originator"
	cancelled     = "cancelled"
	accepted      = "accepted"
	notObserved   = "not_observed"
	errorOutcome  = "error"

	stageImport           = "import"
	stageDataAvailability = "data_availability"
	invalidObject         = "invalid_object"
)

var (
	rootPattern     = regexp.MustCompile(`^0x[0-9a-f]{64}$`)
	gossipIDPattern = regexp.MustCompile(`^0x([0-9a-f]{2}){1,64}$`)
	uint64Pattern   = regexp.MustCompile(`^(0|[1-9]\d{0,19})$`)

	objectKinds   = []string{beaconBlock, envelope}
	hookStatuses  = []string{"available", notExposed, notApplicable}
	pointMissing  = []string{"not_reached", notExposed, notApplicable}
	yesNoUnknown  = []string{"yes", "no", unknown}
	sources       = []string{"gossip", "rpc", "api", "self", replay}
	roles         = []string{originator, "api_submission", "republication", unknown}
	processFailed = []string{"rejected", "decode_error", errorOutcome, "dropped", "expired", cancelled}

	trafficCategories = []string{"attestation", "aggregate", beaconBlock, envelope, "data_availability", "other_cl_gossip"}
)

func contextEvent(o *otlp.Object, r *otlp.Record) *cl.Context {
	c := &cl.Context{
		Envelope:                r.Envelope,
		ClientRevision:          o.String("client_revision", true),
		InstrumentationRevision: o.String("instrumentation_revision", true),
		Protocol:                o.String("protocol", true),
		ProtocolVariant:         o.String("protocol_variant", true),
		GossipIdRule:            o.String("gossip_id_rule", true),
		DeploymentRef:           o.String("deployment_ref", true),
	}

	if chain := o.Object("chain", true); chain != nil {
		c.GenesisValidatorsRoot = chain.Match("genesis_validators_root", true, rootPattern)
		c.GenesisTimeUnixSeconds = chain.UInt("genesis_time_unix_seconds", true, 0)
		c.SlotDurationNs = positive(chain, "slot_duration_ns")

		if c.GetGenesisTimeUnixSeconds().GetValue() > math.MaxUint32 {
			chain.Decoder().Fail(chain.Path("genesis_time_unix_seconds"), "beyond the DateTime range")
		}

		chain.Done()
	}

	if clock := o.Object("clock", true); clock != nil {
		if id := clock.String("source_process_id", true); id != "" && id != r.Envelope.GetProcessId() {
			clock.Decoder().Fail(clock.Path("source_process_id"), "%q is not the emitting process", id)
		}

		c.WallResolutionNs = positive(clock, "wall_resolution_ns")
		c.MonotonicResolutionNs = positive(clock, "monotonic_resolution_ns")
		c.MonotonicOrigin = clock.String("monotonic_origin", true)
		clock.Done()
	}

	values, _ := o.List("coverage", true)
	if len(values) < 1 || len(values) > len(objectKinds) {
		o.Decoder().Fail(o.Path("coverage"), "want 1 or 2 entries, got %d", len(values))
	}

	kinds := map[string]bool{}

	for i, v := range values {
		cov := coverage(o.Decoder().ObjectValue(o.Path("coverage")+"."+strconv.Itoa(i), v))
		if kinds[cov.GetObjectKind()] {
			o.Decoder().Fail(o.Path("coverage")+"."+strconv.Itoa(i), "duplicate object_kind %q", cov.GetObjectKind())
		}

		kinds[cov.GetObjectKind()] = true
		c.Coverage = append(c.Coverage, cov)
	}

	if limits := o.Object("limits", true); limits != nil {
		c.DedupSlots = constant(limits, "dedup_slots", 64)
		c.MaxTrackedReceipts = constant(limits, "max_tracked_receipts", 4096)
		c.SummaryTimeoutSlots = constant(limits, "summary_timeout_slots", 2)
		limits.Done()
	}

	return c
}

func coverage(o *otlp.Object) *cl.Coverage {
	c := &cl.Coverage{
		ObjectKind:                  o.Enum("object_kind", true, objectKinds...),
		ReceiptAfterDecompression:   o.Enum("receipt_after_decompression", true, yesNoUnknown...),
		ReceiptAfterDeduplication:   o.Enum("receipt_after_deduplication", true, yesNoUnknown...),
		ReceiptAfterValidationQueue: o.Enum("receipt_after_validation_queue", true, yesNoUnknown...),
		ReceiveSources:              enumList(o, "receive_sources", 1, sources),
		PublicationRoles:            enumList(o, "publication_roles", 0, roles),
	}

	if h := o.Object("hooks", true); h != nil {
		c.Handoff = hook(h, "handoff")
		c.NetworkResult = hook(h, "network_result")
		c.Receipt = hook(h, "receipt")
		c.Decode = hook(h, "decode")
		c.Validation = hook(h, "validation")
		c.ImportHook = hook(h, "import")
		c.PayloadAvailable = hook(h, "payload_available")
		c.ExecutionValidation = hook(h, "execution_validation")
		h.Done()
	}

	o.Done()

	return c
}

func hook(o *otlp.Object, key string) *cl.Hook {
	h := o.Object(key, true)
	if h == nil {
		return nil
	}

	result := &cl.Hook{Status: h.Enum("status", true, hookStatuses...), Description: h.String("description", true)}
	h.Done()

	return result
}

func objectPublished(o *otlp.Object, r *otlp.Record) *cl.ObjectPublished {
	p := &cl.ObjectPublished{
		Envelope:      r.Envelope,
		PublicationId: localID(o, r, "publication"),
		ObjectKind:    o.Enum("object_kind", true, objectKinds...),
		Role:          o.Enum("role", true, roles...),
		Handoff:       timeOf(o, r, "handoff"),
		Invoked:       point(o, r, "invoked"),
		Returned:      point(o, r, "returned"),
		Terminal:      timeOf(o, r, "terminal"),
		Outcome:       o.Enum("outcome", true, accepted, "failed", "duplicate_suppressed", notObserved),
		Reason:        o.Enum("reason", true, reasonNone, "duplicate", "no_peers", "queue_full", "encode_error", "invalid", cancelled, "timeout", "other"),
	}
	p.Object = object(o, p.GetObjectKind())
	p.Message = message(o)
	p.OriginBasis, p.OriginReference = publicationOrigin(o, p.GetObject(), p.GetRole())

	check := o.Decoder()

	switch p.GetOutcome() {
	case accepted:
		requireTimes(o, "an accepted publication needs invoked and returned times", p.GetInvoked(), p.GetReturned())
		requireReason(o, p.GetReason(), reasonNone)
	case "duplicate_suppressed":
		requireReason(o, p.GetReason(), "duplicate")
	case "failed":
		if p.GetReason() == reasonNone || p.GetReason() == "duplicate" {
			check.Fail(o.Path("reason"), "%q is not a failure reason", p.GetReason())
		}
	case notObserved:
		requireReason(o, p.GetReason(), "timeout")

		if p.GetReturned().GetMissing() != notExposed {
			check.Fail(o.Path("returned"), "an unobserved result must be not_exposed")
		}
	}

	occurredAt(o, r, p.GetTerminal())
	ordered(o, p.GetTerminal(), p.GetHandoff(), p.GetInvoked().GetTime(), p.GetReturned().GetTime())

	return p
}

func publicationOrigin(o *otlp.Object, obj *cl.Object, role string) (basis, reference string) {
	if origin := o.Object("origin", true); origin != nil {
		basis = origin.Enum("basis", true, "local_duty", "configured_producer", unknown)
		if basis != unknown && basis != "" {
			reference = origin.String("reference", true)
		}

		origin.Done()
	}

	check := o.Decoder()

	switch {
	case obj.GetMissing() == notDecoded:
		check.Fail(o.Path("object"), "a publication already has a decoded object")
	case role == originator && basis == unknown:
		check.Fail(o.Path("origin"), "an originator needs origin evidence")
	case role != originator && basis != unknown:
		check.Fail(o.Path("origin"), "only an originator has origin evidence")
	}

	return basis, reference
}

func objectReceived(o *otlp.Object, r *otlp.Record) *cl.ObjectReceived {
	p := &cl.ObjectReceived{
		Envelope:   r.Envelope,
		ReceiptId:  localID(o, r, "receipt"),
		ObjectKind: o.Enum("object_kind", true, objectKinds...),
		Message:    message(o),
		Source:     o.Enum("source", true, sources...),
		Received:   timeOf(o, r, "received"),
	}

	if p.GetSource() == replay && r.Envelope.GetMode() != replay {
		o.Decoder().Fail(o.Path("source"), "a replayed delivery needs mode replay")
	}

	occurredAt(o, r, p.GetReceived())

	return p
}

func objectProcessed(o *otlp.Object, r *otlp.Record) *cl.ObjectProcessed {
	p := &cl.ObjectProcessed{
		Envelope:           r.Envelope,
		AttemptId:          localID(o, r, "attempt"),
		ReceiptId:          localID(o, r, "receipt"),
		ObjectKind:         o.Enum("object_kind", true, objectKinds...),
		Admitted:           timeOf(o, r, "admitted"),
		DecodeStarted:      point(o, r, "decode_started"),
		DecodeFinished:     point(o, r, "decode_finished"),
		ValidationStarted:  point(o, r, "validation_started"),
		ValidationFinished: point(o, r, "validation_finished"),
		Terminal:           timeOf(o, r, "terminal"),
		Outcome:            o.Enum("outcome", true, append([]string{accepted, "ignored", "deferred"}, processFailed...)...),
		Reason:             o.Enum("reason", true, reasonNone, "duplicate", "unknown_parent", "invalid", "queue_full", "decode_error", "timeout", cancelled, "other"),
	}
	p.Object = object(o, p.GetObjectKind())
	p.Message = message(o)

	if readiness := o.Object("readiness", true); readiness != nil {
		p.Imported = point(readiness, r, "imported")
		p.PayloadAvailable = point(readiness, r, "payload_available")
		p.ExecutionValidated = point(readiness, r, "execution_validated")
		p.ExecutionStatus = readiness.Enum("execution_status", true, "valid", "invalid", "syncing", accepted, notObserved, notApplicable)
		readiness.Done()

		checkReadiness(readiness, p)
	}

	check := o.Decoder()

	switch {
	case p.GetOutcome() == accepted:
		if p.GetObject().GetMissing() != "" {
			check.Fail(o.Path("object"), "an accepted object must be decoded")
		}

		requireTimes(o, "an accepted attempt needs validation times", p.GetValidationStarted(), p.GetValidationFinished())
		requireReason(o, p.GetReason(), reasonNone)
	case p.GetOutcome() == "decode_error":
		if p.GetObject().GetMissing() != notDecoded {
			check.Fail(o.Path("object"), "a decode failure has no decoded object")
		}

		if p.GetValidationStarted().GetTime() != nil || p.GetValidationFinished().GetTime() != nil {
			check.Fail(o.Path("validation_started"), "a decode failure has no validation")
		}
	}

	if errorType(p.GetOutcome(), "", processFailed...) != "" && p.GetReason() == reasonNone {
		check.Fail(o.Path("reason"), "a failed attempt needs a reason")
	}

	occurredAt(o, r, p.GetTerminal())
	ordered(o, p.GetTerminal(), p.GetAdmitted(), p.GetDecodeStarted().GetTime(), p.GetDecodeFinished().GetTime(), p.GetValidationStarted().GetTime(), p.GetValidationFinished().GetTime())
	ordered(o, p.GetTerminal(), p.GetImported().GetTime())
	ordered(o, p.GetTerminal(), p.GetPayloadAvailable().GetTime())
	ordered(o, p.GetTerminal(), p.GetExecutionValidated().GetTime())

	return p
}

func checkReadiness(o *otlp.Object, p *cl.ObjectProcessed) {
	responded := p.GetExecutionValidated().GetTime() != nil

	switch status := p.GetExecutionStatus(); {
	case p.GetObjectKind() == beaconBlock && (p.GetPayloadAvailable().GetMissing() != notApplicable || p.GetExecutionValidated().GetMissing() != notApplicable || status != notApplicable):
		o.Decoder().Fail(o.Path("execution_status"), "payload availability and execution results are not applicable to blocks")
	case responded && (status == notObserved || status == notApplicable):
		o.Decoder().Fail(o.Path("execution_status"), "an execution response needs a status")
	case !responded && status != notObserved && status != notApplicable && status != "":
		o.Decoder().Fail(o.Path("execution_status"), "status %q needs an execution response", status)
	}
}

func objectStage(o *otlp.Object, r *otlp.Record) *cl.ObjectStage {
	p := &cl.ObjectStage{
		Envelope:   r.Envelope,
		StageId:    localID(o, r, "stage_id"),
		ObjectKind: o.Enum("object_kind", true, objectKinds...),
		Stage:      o.Enum("stage", true, stageImport, stageDataAvailability, "execution"),
		Observed:   timeOf(o, r, "observed"),
		Outcome:    o.Enum("outcome", true, "success", "valid", "invalid", "syncing", accepted, errorOutcome, cancelled),
		Reason:     o.Enum("reason", true, reasonNone, invalidObject, "invalid_block_hash", "storage_error", "rpc_error", "timeout", cancelled, "other"),
	}
	p.Object = object(o, p.GetObjectKind())
	p.Message = message(o)
	p.RelatedReceiptId, p.RelatedReceiptMissing = relatedID(o, r, "related_receipt")
	p.RelatedAttemptId, p.RelatedAttemptMissing = relatedID(o, r, "related_attempt")

	check := o.Decoder()

	if p.GetObject().GetMissing() != "" {
		check.Fail(o.Path("object"), "a stage result needs a decoded object")
	}

	if p.GetObjectKind() == beaconBlock && p.GetStage() != "" && p.GetStage() != stageImport {
		check.Fail(o.Path("stage"), "blocks only have an import stage")
	}

	outcomes := []string{"success", errorOutcome, cancelled}
	if p.GetStage() == "execution" {
		outcomes = []string{"valid", "invalid", "syncing", accepted, errorOutcome, cancelled}
	}

	if !slices.Contains(outcomes, p.GetOutcome()) && p.GetOutcome() != "" {
		check.Fail(o.Path("outcome"), "%q is not an outcome of stage %q", p.GetOutcome(), p.GetStage())
	}

	switch p.GetOutcome() {
	case "success", "valid", "syncing", accepted:
		requireReason(o, p.GetReason(), reasonNone)
	case "invalid":
		requireReason(o, p.GetReason(), invalidObject, "invalid_block_hash")
	case errorOutcome:
		reasons := []string{"storage_error", "rpc_error", "timeout", "other"}
		if r.Envelope.GetSchemaVersion() == SchemaVersion05 && (p.GetStage() == stageImport || p.GetStage() == stageDataAvailability) {
			reasons = append(reasons, invalidObject)
		}

		requireReason(o, p.GetReason(), reasons...)
	case cancelled:
		requireReason(o, p.GetReason(), cancelled)
	}

	occurredAt(o, r, p.GetObserved())

	return p
}

func trafficContext(o *otlp.Object, r *otlp.Record) *cl.TrafficContext {
	c := &cl.TrafficContext{
		Envelope:                r.Envelope,
		Network:                 o.String("network", true),
		GenesisValidatorsRoot:   o.Match("genesis_validators_root", true, rootPattern),
		GenesisTimeUnixNs:       o.UnixNano("genesis_time_unix_ns", true),
		SlotDurationNs:          positive(o, "slot_duration_ns"),
		ClientVersion:           o.String("client_version", true),
		NetworkLibraryRevision:  o.String("network_library_revision", true),
		InstrumentationRevision: o.String("instrumentation_revision", true),
		DeploymentRef:           o.String("deployment_ref", true),
		SubscriptionConfigRef:   o.String("subscription_config_ref", true),
	}

	values, _ := o.List("descriptors", true)
	if len(values) < 6 || len(values) > 16 {
		o.Decoder().Fail(o.Path("descriptors"), "want 6 to 16 descriptors, got %d", len(values))
	}

	series := map[string]bool{}

	for i, v := range values {
		path := o.Path("descriptors") + "." + strconv.Itoa(i)
		d := o.Decoder().ObjectValue(path, v)
		desc := &cl.TrafficDescriptor{
			Category:       d.Enum("category", true, trafficCategories...),
			Protocol:       d.Enum("protocol", true, "gossipsub"),
			Representation: d.Enum("representation", true, "complete_payload", "partial_body", "partial_metadata"),
			Encoding:       d.Enum("encoding", true, "snappy", "uncompressed", "opaque"),
			Rx:             capability(d, "rx"),
			Tx:             capability(d, "tx"),
		}

		if id := d.UInt("id", true, 0); id != nil && id.GetValue() != uint64(i) {
			d.Decoder().Fail(d.Path("id"), "want contiguous IDs from 0, got %d", id.GetValue())
		}

		desc.Id = uint32(i)

		if key := desc.GetCategory() + "/" + desc.GetRepresentation(); series[key] {
			d.Decoder().Fail(path, "duplicate descriptor %s", key)
		} else {
			series[key] = true
		}

		d.Done()

		c.Descriptors = append(c.Descriptors, desc)
	}

	if r.Envelope.GetSchemaVersion() == SchemaVersion05 {
		checkDescriptors05(o, c.GetDescriptors())
	}

	return c
}

func capability(o *otlp.Object, key string) *cl.TrafficCapability {
	c := o.Object(key, true)
	if c == nil {
		return nil
	}

	result := &cl.TrafficCapability{
		Status:             c.Enum("status", true, "observed", notExposed, notApplicable),
		Hook:               c.String("hook", true),
		DispatchBeforeHook: c.String("dispatch_before_hook", true),
	}
	c.Done()

	return result
}

func localProcess(o *otlp.Object, r *otlp.Record) {
	if id := o.String("process_id", true); id != "" && id != r.Envelope.GetProcessId() {
		o.Decoder().Fail(o.Path("process_id"), "%q is not the emitting process", id)
	}
}

func localID(o *otlp.Object, r *otlp.Record, key string) string {
	ref := o.Object(key, true)
	if ref == nil {
		return ""
	}

	localProcess(ref, r)
	id := ref.String("id", true)
	ref.Done()

	return id
}

func relatedID(o *otlp.Object, r *otlp.Record, key string) (id, missing string) {
	ref := o.Object(key, true)
	if ref == nil {
		return "", ""
	}

	if ref.Has(missingKey) {
		missing = ref.Enum(missingKey, true, notExposed, notApplicable)
	} else {
		localProcess(ref, r)
		id = ref.String("id", true)
	}

	ref.Done()

	return id, missing
}

func timeFields(o *otlp.Object, r *otlp.Record) *cl.Time {
	localProcess(o, r)
	t := &cl.Time{UnixNs: o.UnixNano("unix_ns", true), MonoNs: o.Decimal("mono_ns", true)}
	o.Done()

	return t
}

func timeOf(o *otlp.Object, r *otlp.Record, key string) *cl.Time {
	t := o.Object(key, true)
	if t == nil {
		return nil
	}

	return timeFields(t, r)
}

func point(o *otlp.Object, r *otlp.Record, key string) *cl.Point {
	p := o.Object(key, true)
	if p == nil {
		return nil
	}

	if p.Has(missingKey) {
		missing := p.Enum(missingKey, true, pointMissing...)
		p.Done()

		return &cl.Point{Missing: missing}
	}

	return &cl.Point{Time: timeFields(p, r)}
}

func message(o *otlp.Object) *cl.Message {
	m := o.Object("message", true)
	if m == nil {
		return nil
	}

	result := &cl.Message{}

	if m.Has(missingKey) {
		result.Missing = m.Enum(missingKey, true, notExposed, notApplicable)
	} else {
		result.Topic = m.String("topic", true)
		result.GossipId = m.Match("gossip_id", true, gossipIDPattern)
	}

	m.Done()

	return result
}

func object(o *otlp.Object, kind string) *cl.Object {
	obj := o.Object("object", true)
	if obj == nil {
		return nil
	}

	result := &cl.Object{}

	if obj.Has(missingKey) {
		result.Missing = obj.Enum(missingKey, true, notDecoded, notExposed)
		obj.Done()

		return result
	}

	if k := obj.Enum("kind", true, objectKinds...); k != "" && k != kind {
		obj.Decoder().Fail(obj.Path("kind"), "%q differs from object_kind %q", k, kind)
	}

	result.Slot = obj.UInt("slot", true, 0)
	result.BeaconBlockRoot = rootOrMissing(obj, "beacon_block_root")

	if kind == envelope {
		result.BuilderIndex = uint64Decimal(obj, "builder_index")
		result.ExecutionBlockHash = rootOrMissing(obj, "execution_block_hash")
		result.SignedEnvelopeRoot = rootOrMissing(obj, "signed_envelope_root")
	} else {
		result.ProposerIndex = obj.UInt("proposer_index", true, 0)
	}

	obj.Done()

	return result
}

func rootOrMissing(o *otlp.Object, key string) string {
	v := o.Value(key, true)
	if v == nil {
		return ""
	}

	if _, ok := v.GetValue().(*commonv1.AnyValue_KvlistValue); ok {
		m := o.Decoder().ObjectValue(o.Path(key), v)
		m.Enum(missingKey, true, notExposed)
		m.Done()

		return ""
	}

	root := o.Decoder().StringValue(o.Path(key), v)
	if root != "" && !rootPattern.MatchString(root) {
		o.Decoder().Fail(o.Path(key), "%q is not a 32-byte root", root)

		return ""
	}

	return root
}

func uint64Decimal(o *otlp.Object, key string) *wrapperspb.UInt64Value {
	s := o.Match(key, true, uint64Pattern)
	if s == "" {
		return nil
	}

	n, err := strconv.ParseUint(s, 10, 64)
	if err != nil {
		o.Decoder().Fail(o.Path(key), "%q exceeds uint64", s)

		return nil
	}

	return wrapperspb.UInt64(n)
}

func positive(o *otlp.Object, key string) *wrapperspb.UInt64Value {
	n := o.Decimal(key, true)
	if n != nil && n.GetValue() == 0 {
		o.Decoder().Fail(o.Path(key), "must be positive")
	}

	return n
}

func constant(o *otlp.Object, key string, want uint64) *wrapperspb.UInt64Value {
	n := o.UInt(key, true, 0)
	if n != nil && n.GetValue() != want {
		o.Decoder().Fail(o.Path(key), "must be %d", want)
	}

	return n
}

func enumList(o *otlp.Object, key string, minimum int, allowed []string) []string {
	values, _ := o.List(key, true)
	if len(values) < minimum {
		o.Decoder().Fail(o.Path(key), "want at least %d entries", minimum)
	}

	result := make([]string, 0, len(values))

	for i, v := range values {
		path := o.Path(key) + "." + strconv.Itoa(i)

		s := o.Decoder().StringValue(path, v)
		switch {
		case !slices.Contains(allowed, s):
			o.Decoder().Fail(path, "%q is not one of %v", s, allowed)
		case slices.Contains(result, s):
			o.Decoder().Fail(path, "duplicate %q", s)
		}

		result = append(result, s)
	}

	return result
}

func requireReason(o *otlp.Object, reason string, allowed ...string) {
	if reason != "" && !slices.Contains(allowed, reason) {
		o.Decoder().Fail(o.Path("reason"), "%q is not one of %v for this outcome", reason, allowed)
	}
}

func requireTimes(o *otlp.Object, message string, points ...*cl.Point) {
	for _, p := range points {
		if p != nil && p.GetTime() == nil {
			o.Decoder().Fail(o.Path("outcome"), "%s", message)

			return
		}
	}
}

func occurredAt(o *otlp.Object, r *otlp.Record, t *cl.Time) {
	if t.GetUnixNs() != nil && uint64(r.Time.UnixNano()) != t.GetUnixNs().GetValue() {
		o.Decoder().Fail(o.Path("timestamp"), "record timestamp %d is not the occurrence time %d", r.Time.UnixNano(), t.GetUnixNs().GetValue())
	}
}

func ordered(o *otlp.Object, terminal *cl.Time, times ...*cl.Time) {
	var last uint64

	for _, t := range append(times, terminal) {
		if t.GetMonoNs() == nil {
			continue
		}

		if t.GetMonoNs().GetValue() < last {
			o.Decoder().Fail(o.Path("mono_ns"), "monotonic boundaries are out of order")

			return
		}

		last = t.GetMonoNs().GetValue()
	}
}
