package pq

import (
	"encoding/json"
	"regexp"
	"strconv"
	"strings"

	commonv1 "go.opentelemetry.io/proto/otlp/common/v1"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

var (
	hexPattern  = regexp.MustCompile(`^0x(?:[0-9a-f]{2})+$`)
	rootPattern = regexp.MustCompile(`^0x[0-9a-f]{64}$`)
)

const (
	missingKey  = "missing"
	notExposed  = "not_exposed"
	maxSSZChars = 516
)

var (
	pointMissing   = []string{"not_reached", notExposed, "not_applicable"}
	reasons        = []string{"none", "invalid", "duplicate", "already_covered", "missing_state", "no_inputs", "deadline", "reorg", "shutdown", "backend_error", "queue_full", "other", "decode_error", "early_gate", "dependency_timeout", "pool_error", "duplicate_suppressed", "accepted_zero_recipients"}
	metadataStatus = []string{"decoded", "malformed", "not_decoded", notExposed}
	verifyScopes   = []string{"backend", "caller"}
)

func processID(o *otlp.Object, key string) string {
	id := o.String(key, true)
	if id != "" && !otlp.IsUUID(id) {
		o.Decoder().Fail(o.Path(key), "%q is not a UUID", id)
	}

	return id
}

func timeFields(o *otlp.Object) *pq.Time {
	t := &pq.Time{
		ProcessId: processID(o, "process_id"),
		UnixNs:    o.UnixNano("unix_ns", true),
		MonoNs:    o.Decimal("mono_ns", true),
	}
	o.Done()

	return t
}

func timeOf(o *otlp.Object, key string, required bool) *pq.Time {
	t := o.Object(key, required)
	if t == nil {
		return nil
	}

	return timeFields(t)
}

func point(o *otlp.Object, key string, required bool) *pq.Point {
	p := o.Object(key, required)
	if p == nil {
		return nil
	}

	if p.Has(missingKey) {
		missing := p.Enum(missingKey, true, pointMissing...)
		p.Done()

		return &pq.Point{Missing: missing}
	}

	return &pq.Point{Time: timeFields(p)}
}

func refFields(o *otlp.Object) *pq.Ref {
	r := &pq.Ref{ProcessId: processID(o, "process_id"), Id: o.String("id", true)}
	o.Done()

	return r
}

func ref(o *otlp.Object, key string, required bool) *pq.Ref {
	r := o.Object(key, required)
	if r == nil {
		return nil
	}

	return refFields(r)
}

func refList(o *otlp.Object, key string, required bool) (refs []*pq.Ref, present bool) {
	values, present := o.List(key, required)

	for i, v := range values {
		refs = append(refs, refFields(o.Decoder().ObjectValue(o.Path(key)+"."+strconv.Itoa(i), v)))
	}

	return refs, present
}

func messageFields(o *otlp.Object, allowNotCreated bool) *pq.Message {
	m := &pq.Message{Topic: o.String("topic", true)}

	if allowNotCreated && o.Has(missingKey) {
		m.Missing = o.Enum(missingKey, true, "not_created")
	} else {
		m.GossipId = o.Match("gossip_id", true, hexPattern)
	}

	o.Done()

	return m
}

func message(o *otlp.Object, key string, allowNotCreated bool) *pq.Message {
	m := o.Object(key, true)
	if m == nil {
		return nil
	}

	return messageFields(m, allowNotCreated)
}

func missingOr(o *otlp.Object, key string, allowed []string, value func(path string, v *commonv1.AnyValue)) string {
	v := o.Value(key, true)
	if v == nil {
		return ""
	}

	if _, ok := v.GetValue().(*commonv1.AnyValue_KvlistValue); ok {
		m := o.Decoder().ObjectValue(o.Path(key), v)
		reason := m.Enum(missingKey, true, allowed...)
		m.Done()

		return reason
	}

	value(o.Path(key), v)

	return ""
}

func uintOrMissing(o *otlp.Object, key string, allowed ...string) (n *wrapperspb.UInt64Value, reason string) {
	reason = missingOr(o, key, allowed, func(path string, v *commonv1.AnyValue) {
		n = o.Decoder().UIntValue(path, v)
	})

	return n, reason
}

func rootOrMissing(o *otlp.Object, key string) string {
	var root string

	missingOr(o, key, []string{notExposed}, func(path string, v *commonv1.AnyValue) {
		root = o.Decoder().StringValue(path, v)
		if root != "" && !rootPattern.MatchString(root) {
			o.Decoder().Fail(path, "%q is not a 32-byte root", root)
		}
	})

	return root
}

func aggregationBits(o *otlp.Object, key string) *pq.AggregationBits {
	a := o.Object(key, true)
	if a == nil {
		return nil
	}

	bits := &pq.AggregationBits{}

	switch {
	case a.Has(missingKey) && !a.Has("bit_length"):
		bits.Missing = a.Enum(missingKey, true, notExposed)
	case a.Has(missingKey):
		bits.BitLength = a.UInt("bit_length", true, 2049)
		bits.Missing = a.Enum(missingKey, true, "limit_exceeded")
	default:
		bits.BitLength = a.UInt("bit_length", true, 0)
		bits.Ssz = a.Match("ssz", true, hexPattern)

		if bits.GetBitLength().GetValue() > 2048 || len(bits.GetSsz()) > maxSSZChars {
			a.Decoder().Fail(a.Path("ssz"), "bitlist exceeds 2048 data bits")
		}
	}

	a.Done()

	return bits
}

func committee(o *otlp.Object, key string) *pq.Committee {
	c := o.Object(key, true)
	if c == nil {
		return nil
	}

	result := &pq.Committee{}

	if c.Has(missingKey) {
		result.Missing = c.Enum(missingKey, true, "not_checked", "missing_state", notExposed)
	} else {
		result.Members = c.UInt("members", true, 0)
		result.StateRoot = rootOrMissing(c, "state_root")
	}

	c.Done()

	return result
}

func vote(o *otlp.Object, key string) *pq.Vote {
	v := o.Object(key, false)
	if v == nil {
		return nil
	}

	result := &pq.Vote{}
	result.Slot, _ = uintOrMissing(v, "slot", notExposed)
	result.CommitteeIndex, result.CommitteeIndexMissing = uintOrMissing(v, "committee_index", notExposed, "invalid_committee_bits")
	result.AttestationDataRoot = rootOrMissing(v, "attestation_data_root")
	result.Signers, _ = uintOrMissing(v, "signers", notExposed)
	result.AggregationBits = aggregationBits(v, "aggregation_bits")
	result.Committee = committee(v, "committee")
	v.Done()

	return result
}

func sizes(o *otlp.Object, key string) *pq.Sizes {
	s := o.Object(key, false)
	if s == nil {
		return nil
	}

	result := &pq.Sizes{}
	result.SszBytes, _ = uintOrMissing(s, "ssz_bytes", notExposed)
	result.CompressedPayloadBytes, _ = uintOrMissing(s, "compressed_payload_bytes", notExposed)
	result.ProofBytes, _ = uintOrMissing(s, "proof_bytes", notExposed)
	s.Done()

	return result
}

func metadata(o *otlp.Object) (status string, v *pq.Vote, s *pq.Sizes) {
	status = o.Enum("metadata_status", true, metadataStatus...)
	v = vote(o, "vote")
	s = sizes(o, "sizes")

	if decoded := status == "decoded"; decoded != (v != nil) || decoded != (s != nil) {
		o.Decoder().Fail(o.Path("metadata_status"), "vote and sizes must be present exactly when metadata_status is decoded")
	}

	return status, v, s
}

func slotList(o *otlp.Object, key string) *pq.SlotList {
	values, present := o.List(key, false)
	if !present {
		return nil
	}

	list := &pq.SlotList{Slots: make([]uint64, 0, len(values))}

	for i, v := range values {
		list.Slots = append(list.Slots, o.Decoder().UIntValue(o.Path(key)+"."+strconv.Itoa(i), v).GetValue())
	}

	return list
}

func workload(o *otlp.Object, key string) *pq.Workload {
	w := o.Object(key, true)
	if w == nil {
		return nil
	}

	result := &pq.Workload{
		Kind:                   w.Enum("kind", true, "committee", "merge"),
		Purpose:                w.Enum("purpose", true, "committee_duty", "proposal_preparation", "reusable_preparation"),
		CommitteeIndex:         w.UInt("committee_index", false, 0),
		CommitteesPerSlot:      w.UInt("committees_per_slot", false, 1),
		CommitteeMembers:       w.UInt("committee_members", false, 1),
		Signatures:             w.UInt("signatures", false, 0),
		ProposalSlot:           w.UInt("proposal_slot", false, 0),
		VoteSlot:               w.UInt("vote_slot", false, 0),
		VoteSlots:              slotList(w, "vote_slots"),
		InputProofs:            w.UInt("input_proofs", false, 0),
		InputMessages:          w.UInt("input_messages", false, 1),
		RawSignatures:          w.UInt("raw_signatures", false, 0),
		Sequence:               ref(w, "sequence", false),
		AttemptIndex:           w.UInt("attempt_index", false, 1),
		Baseline:               ref(w, "baseline", false),
		Plan:                   ref(w, "plan", false),
		PlanCallIndex:          w.UInt("plan_call_index", false, 1),
		PreviousRetainedResult: ref(w, "previous_retained_result", false),
	}
	w.Done()

	return result
}

func submissionConcurrency(o *otlp.Object, key string) *pq.SubmissionConcurrency {
	s := o.Object(key, false)
	if s == nil {
		return nil
	}

	result := &pq.SubmissionConcurrency{
		Sampled:                 timeOf(s, "sampled", true),
		Pool:                    s.String("pool", true),
		ActiveJobsExcludingSelf: s.UInt("active_jobs_excluding_self", true, 0),
		QueuedJobsExcludingSelf: s.UInt("queued_jobs_excluding_self", true, 0),
	}
	s.Done()

	return result
}

func trafficScope(o *otlp.Object, key, copyBasis string) *pq.TrafficScope {
	s := o.Object(key, true)
	if s == nil {
		return nil
	}

	result := &pq.TrafficScope{
		CodeLocation:    s.String("code_location", true),
		PayloadEncoding: s.Enum("payload_encoding", true, "compressed", "uncompressed", "unavailable"),
		CopyBasis:       s.Enum("copy_basis", true, copyBasis, "unavailable"),
	}
	s.Done()

	return result
}

func trafficCounts(o *otlp.Object, key string) *pq.TrafficCounts {
	c := o.Object(key, true)
	if c == nil {
		return nil
	}

	result := &pq.TrafficCounts{}

	if c.Has(missingKey) {
		result.Missing = c.Enum(missingKey, true, notExposed, "not_observed")
	} else {
		result.PayloadBytes = c.UInt("payload_bytes", true, 0)
		result.MessageCopies = c.UInt("message_copies", true, 0)
	}

	c.Done()

	return result
}

func jsonObject(o *otlp.Object, key string) *wrapperspb.StringValue {
	m := o.Object(key, false)
	if m == nil {
		return nil
	}

	var b strings.Builder

	b.WriteByte('{')

	for i, k := range m.Keys() {
		if i > 0 {
			b.WriteByte(',')
		}

		name, _ := json.Marshal(k)
		b.Write(name)
		b.WriteByte(':')

		switch v := m.Value(k, true).GetValue().(type) {
		case *commonv1.AnyValue_StringValue:
			s, _ := json.Marshal(v.StringValue)
			b.Write(s)
		case *commonv1.AnyValue_IntValue:
			b.WriteString(strconv.FormatInt(v.IntValue, 10))
		case *commonv1.AnyValue_BoolValue:
			b.WriteString(strconv.FormatBool(v.BoolValue))
		default:
			m.Decoder().Fail(m.Path(k), "want a string, integer or boolean")
		}
	}

	b.WriteByte('}')

	return wrapperspb.String(b.String())
}
