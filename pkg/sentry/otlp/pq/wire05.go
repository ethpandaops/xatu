package pq

import (
	"encoding/hex"
	"slices"

	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

const (
	notReached       = "not_reached"
	notApplicable    = "not_applicable"
	accepted         = "accepted"
	rejected         = "rejected"
	decoded          = "decoded"
	resolved         = "resolved"
	pending          = "pending"
	unknown          = "unknown"
	inserted         = "inserted"
	alreadyAvailable = "already_available"
	notInserted      = "not_inserted"
	decodeError      = "decode_error"
	errorOutcome     = "error"
	committeeKind    = "committee"
)

var (
	unresolvedOutcomes = []string{unknown, pending, notReached}
	openOutcomes       = []string{unknown, pending}
	poolEligible       = []string{inserted, alreadyAvailable, errorOutcome, pending}
)

func observedPoint(o *otlp.Object, key string, required bool) *pq.Point {
	p := point(o, key, required)
	if m := p.GetMissing(); m != "" && m != notExposed {
		o.Decoder().Fail(o.Path(key), "want a time or not_exposed, got %s", m)
	}

	return p
}

func closedAt(o *otlp.Object, r *otlp.Record) *pq.Closed {
	c := o.Object("closed", true)
	if c == nil {
		return nil
	}

	result := &pq.Closed{At: timeOf(c, "at", true), Cause: c.Enum("cause", true, resolved, "expired", "interrupted")}
	c.Done()

	if at := result.GetAt(); at != nil {
		if at.GetProcessId() != r.Envelope.GetProcessId() {
			o.Decoder().Fail(o.Path("closed.at.process_id"), "%q is not the emitting process", at.GetProcessId())
		}

		if uint64(r.Time.UnixNano()) != at.GetUnixNs().GetValue() {
			o.Decoder().Fail(o.Path("closed.at.unix_ns"), "differs from the record time, the occurrence of a summary")
		}
	}

	return result
}

func admission(o *otlp.Object) *pq.Admission {
	a := o.Object("admission", true)
	if a == nil {
		return nil
	}

	result := &pq.Admission{Outcome: a.Enum("outcome", true, accepted, rejected, unknown, pending, notReached, notApplicable)}

	switch result.GetOutcome() {
	case accepted:
		result.At = observedPoint(a, "at", true)
	case rejected:
		result.At = observedPoint(a, "at", true)
		result.Reason = a.Enum("reason", true, "queue_full", "shutdown", "other")
	}

	a.Done()

	return result
}

func publicationResult(o *otlp.Object) *pq.PublicationResult {
	p := o.Object("result", true)
	if p == nil {
		return nil
	}

	result := &pq.PublicationResult{Outcome: p.Enum("outcome", true, accepted, "duplicate_suppressed", "cancelled", "failed", pending, unknown)}
	if slices.Contains(openOutcomes, result.GetOutcome()) || result.GetOutcome() == "" {
		p.Done()

		return result
	}

	result.At = observedPoint(p, "at", true)

	switch result.GetOutcome() {
	case accepted:
		result.Stage = p.Enum("stage", true, "network")
		result.Reason = p.Enum("reason", false, "none", "accepted_zero_recipients")
	case "duplicate_suppressed":
		result.Stage = p.Enum("stage", true, "local", "network")
		result.Reason = p.Enum("reason", true, "duplicate")
	case "cancelled":
		result.Stage = p.Enum("stage", true, "local", "network")
		result.Reason = p.Enum("reason", true, "cancelled")
	case "failed":
		result.Stage = p.Enum("stage", true, "local", "network")
		result.Reason = p.Enum("reason", true, "queue_full", "encode_error", "no_peers", "invalid", "timeout", "other", "shutdown")
	}

	p.Done()

	return result
}

func aggregateProcessed05(o *otlp.Object, r *otlp.Record) *pq.AggregateProcessed {
	e := &pq.AggregateProcessed{
		Envelope:         r.Envelope,
		Message:          message(o, "message", false),
		Attempt:          ref(o, "attempt", true),
		Submitted:        point(o, "submitted", true),
		Admission:        admission(o),
		Started:          point(o, "started", true),
		Finished:         point(o, "finished", true),
		Usable:           point(o, "usable", true),
		Outcome:          o.Enum("outcome", true, accepted, rejected, "ignored", "deferred", errorOutcome, "dropped", "cancelled", unknown, pending, notReached),
		DecisionStage:    o.Enum("decision_stage", false, "decode", "precheck", "queue", "validation"),
		PoolOutcome:      o.Enum("pool_outcome", true, inserted, alreadyAvailable, notInserted, notApplicable, errorOutcome, pending, unknown),
		Reason:           o.Enum("reason", true, reasons...),
		PoolReason:       o.Enum("pool_reason", false, reasons...),
		Batch:            ref(o, "batch", false),
		ProofVerifyNs:    o.Decimal("proof_verify_ns", false),
		ProofVerifyScope: o.Enum("proof_verify_scope", false, verifyScopes...),
		Closed:           closedAt(o, r),
	}
	e.ReceiptAttempt, e.ReceiptAttemptMissing = receiptRef(o)
	e.MetadataStatus, e.Vote, e.Sizes = metadata(o)

	checkProcessed05(o, e)
	checkSummary(o, e.GetClosed(), e.GetSubmitted(), e.GetAdmission().GetAt(), e.GetStarted(), e.GetFinished())
	checkSummary(o, e.GetClosed(), e.GetUsable())
	checkMetadata(o, e.GetMetadataStatus(), e.GetVote(), e.GetSizes(), e.GetOutcome() == accepted || slices.Contains([]string{inserted, alreadyAvailable}, e.GetPoolOutcome()))

	return e
}

func receiptRef(o *otlp.Object) (r *pq.Ref, missing string) {
	attempt := o.Object("receipt_attempt", true)
	if attempt == nil {
		return nil, ""
	}

	if attempt.Has(missingKey) {
		missing = attempt.Enum(missingKey, true, notExposed)
		attempt.Done()

		return nil, missing
	}

	return refFields(attempt), ""
}

func missingIs(p *pq.Point, allowed ...string) bool {
	return p.GetTime() == nil && slices.Contains(allowed, p.GetMissing())
}

func checkProcessed05(o *otlp.Object, e *pq.AggregateProcessed) {
	checkDecision05(o, e)
	checkResolution05(o, e)
}

func checkDecision05(o *otlp.Object, e *pq.AggregateProcessed) {
	d := o.Decoder()
	fail := func(key, format string, args ...any) { d.Fail(o.Path(key), format, args...) }
	outcome, pool, stage, status := e.GetOutcome(), e.GetPoolOutcome(), e.GetDecisionStage(), e.GetMetadataStatus()
	unresolved := slices.Contains(unresolvedOutcomes, outcome)

	if e.GetProofVerifyNs() != nil && e.GetProofVerifyScope() == "" {
		fail("proof_verify_scope", "required with proof_verify_ns")
	}

	if (outcome == accepted || pool == inserted || pool == alreadyAvailable) && status != decoded {
		fail("metadata_status", "an accepted or pool-available aggregate is decoded")
	}

	switch status {
	case "malformed":
		if stage != "decode" || e.GetReason() != decodeError || (outcome != rejected && outcome != errorOutcome) {
			fail("metadata_status", "a malformed aggregate ends at decode with decode_error, rejected or error")
		}

		fallthrough
	case "not_decoded":
		if !missingIs(e.GetStarted(), notReached) || !missingIs(e.GetFinished(), notReached) || !missingIs(e.GetUsable(), notReached) {
			fail("metadata_status", "an undecoded aggregate has unreached validation and usable points")
		}

		if stage == "validation" {
			fail("decision_stage", "an undecoded aggregate has no validation decision")
		}

		if pool != notInserted && pool != notApplicable {
			fail("pool_outcome", "an undecoded aggregate is not inserted")
		}
	case decoded:
		if stage == "decode" || e.GetReason() == decodeError {
			fail("decision_stage", "a decoded aggregate has no decode failure")
		}
	}

	if unresolved == (stage != "") {
		fail("decision_stage", "present exactly when the outcome is a decision")
	}

	if unresolved && (e.GetFinished().GetTime() != nil || e.GetReason() != "none") {
		fail("outcome", "an unresolved decision has no finish time and reason none")
	}
}

func checkUsable05(o *otlp.Object, pool string, usable *pq.Point) {
	fail := func(format string, args ...any) { o.Decoder().Fail(o.Path("usable"), format, args...) }

	switch pool {
	case inserted:
		if !missingIs(usable, notExposed) && usable.GetTime() == nil {
			fail("an inserted aggregate has a usable time or not_exposed")
		}
	case unknown:
		if !missingIs(usable, notExposed) {
			fail("an unknown pool outcome has usable not_exposed")
		}
	case pending, errorOutcome, notInserted:
		if !missingIs(usable, notReached) {
			fail("must be not_reached for pool outcome %s", pool)
		}
	case alreadyAvailable:
		if !missingIs(usable, notApplicable) {
			fail("must be not_applicable for an already available aggregate")
		}
	case notApplicable:
		if !missingIs(usable, notApplicable, notReached) {
			fail("must be not_applicable or not_reached without a pool")
		}
	}
}

func checkResolution05(o *otlp.Object, e *pq.AggregateProcessed) {
	d := o.Decoder()
	fail := func(key, format string, args ...any) { d.Fail(o.Path(key), format, args...) }
	outcome, pool, stage := e.GetOutcome(), e.GetPoolOutcome(), e.GetDecisionStage()

	checkUsable05(o, pool, e.GetUsable())

	if e.GetPoolReason() != "" && !slices.Contains([]string{errorOutcome, notInserted, alreadyAvailable}, pool) {
		fail("pool_reason", "only for an error, not_inserted or already_available pool outcome")
	}

	admitted := e.GetAdmission().GetOutcome()
	if (admitted == accepted || admitted == rejected) && !missingIs(e.GetSubmitted(), notExposed) && e.GetSubmitted().GetTime() == nil {
		fail("submitted", "an admission decision has a submission time or not_exposed")
	}

	if admitted == rejected && (outcome != notReached || e.GetClosed().GetCause() != resolved || !missingIs(e.GetStarted(), notReached)) {
		fail("admission", "a refused submission resolves without reaching validation")
	}

	open := slices.Contains(openOutcomes, outcome) || slices.Contains(openOutcomes, pool)
	if cause := e.GetClosed().GetCause(); cause != "" && open == (cause == resolved) {
		fail("closed.cause", "resolved exactly when the decision and pool outcome are known")
	}

	if slices.Contains(poolEligible, pool) && !slices.Contains([]string{accepted, "deferred", unknown}, outcome) {
		fail("pool_outcome", "pool work belongs to an accepted or deferred attempt")
	}

	executed := outcome == accepted || e.GetStarted().GetTime() != nil || e.GetFinished().GetTime() != nil || stage == "validation" || slices.Contains(poolEligible, pool)
	if executed && !slices.Contains([]string{accepted, unknown, notApplicable}, admitted) {
		fail("admission", "executed work was admitted")
	}
}

func aggregatePublication(o *otlp.Object, r *otlp.Record) *pq.AggregatePublication {
	e := &pq.AggregatePublication{
		Envelope:       r.Envelope,
		Message:        message(o, "message", true),
		Publication:    ref(o, "publication", true),
		Invoked:        point(o, "invoked", true),
		Operation:      ref(o, "operation", false),
		Duty:           ref(o, "duty", false),
		DutyRevision:   o.UInt("duty_revision", false, 0),
		Handoff:        observedPoint(o, "handoff", false),
		RecipientCount: o.UInt("recipient_count", false, 0),
		Result:         publicationResult(o),
		Closed:         closedAt(o, r),
	}
	e.MetadataStatus, e.Vote, e.Sizes = metadata(o)

	d := o.Decoder()
	result := e.GetResult()

	switch result.GetStage() {
	case "local":
		if !missingIs(e.GetInvoked(), notReached) {
			d.Fail(o.Path("invoked"), "a local result is decided before invocation")
		}
	case "network":
		if !missingIs(e.GetInvoked(), notExposed) && e.GetInvoked().GetTime() == nil {
			d.Fail(o.Path("invoked"), "a network result has an invocation time or not_exposed")
		}
	}

	if missingIs(e.GetInvoked(), notReached) && e.GetHandoff() == nil {
		d.Fail(o.Path("handoff"), "required when the call was not reached")
	}

	if cause := e.GetClosed().GetCause(); cause != "" && result.GetOutcome() != "" && (result.GetStage() == "") == (cause == resolved) {
		d.Fail(o.Path("closed.cause"), "resolved exactly when the result is known")
	}

	if result.GetOutcome() == accepted && (e.GetMessage().GetMissing() != "" || e.GetMetadataStatus() != decoded) {
		d.Fail(o.Path("result"), "an accepted publication has a gossip ID and decoded metadata")
	}

	if e.GetMessage().GetMissing() != "" && result.GetOutcome() != "failed" && result.GetOutcome() != "cancelled" {
		d.Fail(o.Path("message"), "only a failed or cancelled publication lacks a gossip ID")
	}

	checkSummary(o, e.GetClosed(), e.GetHandoff(), e.GetInvoked(), result.GetAt())
	checkMetadata(o, e.GetMetadataStatus(), e.GetVote(), e.GetSizes(), result.GetOutcome() == accepted)

	return e
}

func checkSummary(o *otlp.Object, closed *pq.Closed, points ...*pq.Point) {
	if closed.GetAt() == nil {
		return
	}

	times := make([]*pq.Time, 0, len(points)+1)
	for _, p := range points {
		if p.GetTime() != nil {
			times = append(times, p.GetTime())
		}
	}

	last := map[string]uint64{}

	for _, t := range append(times, closed.GetAt()) {
		mono := t.GetMonoNs().GetValue()
		if prev, ok := last[t.GetProcessId()]; ok && mono < prev {
			o.Decoder().Fail(o.Path("closed"), "monotonic boundaries of %s are out of order", t.GetProcessId())

			return
		}

		last[t.GetProcessId()] = mono
	}
}

func checkMetadata(o *otlp.Object, status string, v *pq.Vote, s *pq.Sizes, trusted bool) {
	if status != decoded || v == nil || s == nil {
		return
	}

	d := o.Decoder()
	bitsField := v.GetAggregationBits()
	raw, positions := bitlist(o, bitsField)
	signers := v.GetSigners()

	if signers != nil && bitsField.GetBitLength() != nil && signers.GetValue() > bitsField.GetBitLength().GetValue() {
		d.Fail(o.Path("vote.signers"), "exceeds the bit length")
	}

	if raw != nil && signers != nil && signers.GetValue() != positions {
		d.Fail(o.Path("vote.signers"), "%d does not match the bitlist popcount %d", signers.GetValue(), positions)
	}

	if trusted {
		if v.GetCommitteeIndexMissing() == "invalid_committee_bits" {
			d.Fail(o.Path("vote.committee_index"), "an accepted or usable aggregate has valid committee bits")
		}

		if members := v.GetCommittee().GetMembers(); members != nil && bitsField.GetBitLength() != nil && members.GetValue() != bitsField.GetBitLength().GetValue() {
			d.Fail(o.Path("vote.committee.members"), "an accepted or usable aggregate matches its committee length")
		}
	}

	if ssz := s.GetSszBytes(); ssz != nil {
		if proof := s.GetProofBytes(); proof != nil && proof.GetValue() > ssz.GetValue() {
			d.Fail(o.Path("sizes.proof_bytes"), "exceeds ssz_bytes")
		}

		if raw != nil && uint64(len(raw)) > ssz.GetValue() {
			d.Fail(o.Path("sizes.ssz_bytes"), "smaller than the bitlist")
		}
	}
}

func bitlist(o *otlp.Object, b *pq.AggregationBits) (raw []byte, popcount uint64) {
	if b.GetSsz() == "" || b.GetBitLength() == nil {
		return nil, 0
	}

	raw, err := hex.DecodeString(b.GetSsz()[2:])
	length := b.GetBitLength().GetValue()
	path := o.Path("vote.aggregation_bits.ssz")

	switch {
	case err != nil:
		o.Decoder().Fail(path, "%v", err)
	case uint64(len(raw)) != length/8+1:
		o.Decoder().Fail(path, "has %d bytes, want %d for %d bits", len(raw), length/8+1, length)
	default:
		delimiter := byte(1) << (length % 8)
		last := raw[len(raw)-1]

		switch {
		case last&delimiter == 0:
			o.Decoder().Fail(path, "missing SSZ delimiter")
		case uint16(last) >= uint16(delimiter)<<1:
			o.Decoder().Fail(path, "nonzero bits above the delimiter")
		default:
			for _, c := range raw {
				for ; c != 0; c &= c - 1 {
					popcount++
				}
			}

			return raw, popcount - 1
		}
	}

	return nil, 0
}

func checkOperation05(o *otlp.Object, w *pq.Workload, duty *pq.Ref, revision *wrapperspb.UInt64Value) {
	d := o.Decoder()
	path := o.Path("workload")

	switch w.GetKind() {
	case committeeKind:
		if w.GetVoteSlot() == nil || w.GetCommitteeIndex() == nil || w.GetCommitteesPerSlot() == nil || w.GetCommitteeMembers() == nil || w.GetSignatures() == nil {
			d.Fail(path, "a committee workload has vote_slot, committee_index, committees_per_slot, committee_members and signatures")
		}
	case "merge":
		if w.GetVoteSlots() == nil || w.GetInputProofs() == nil || w.GetInputMessages() == nil || w.GetSequence() == nil ||
			w.GetAttemptIndex() == nil || w.GetRawSignatures() == nil || w.GetPlan() == nil || w.GetPlanCallIndex() == nil {
			d.Fail(path, "a merge workload has vote_slots, input_proofs, input_messages, sequence, attempt_index, raw_signatures, plan and plan_call_index")
		} else if w.GetInputProofs().GetValue() == 0 && w.GetRawSignatures().GetValue() == 0 {
			d.Fail(path, "a merge needs input proofs or raw signatures")
		}
	}

	if w.GetPurpose() == "proposal_preparation" && w.GetProposalSlot() == nil {
		d.Fail(path+".proposal_slot", "required for proposal preparation")
	}

	if (duty == nil) != (revision == nil) {
		d.Fail(o.Path("duty"), "duty and duty_revision occur together")
	}

	if (w.GetPurpose() == "committee_duty" || w.GetPurpose() == "proposal_preparation") && duty == nil {
		d.Fail(o.Path("duty"), "required for %s", w.GetPurpose())
	}
}

func checkCompleted05(o *otlp.Object, c *pq.OperationCompleted) {
	d := o.Decoder()

	if c.GetOutcome() == "success" && (c.GetOutputProofBytes() == nil || c.GetReadyKind() == "" || c.GetReady().GetTime() == nil) {
		d.Fail(o.Path("outcome"), "a success has output_proof_bytes, ready_kind and a ready time")
	}

	if (c.GetCallerStarted() == nil) != (c.GetCallerFinished() == nil) || (c.GetRpcStarted() == nil) != (c.GetRpcFinished() == nil) {
		d.Fail(o.Path("timing_scope"), "caller and rpc points occur in pairs")
	}

	scoped := map[string]bool{"caller": c.GetCallerStarted() != nil, "rpc": c.GetRpcStarted() != nil}
	if present, ok := scoped[c.GetTimingScope()]; ok && (!present || !missingIs(c.GetStarted(), notExposed) || !missingIs(c.GetBackendFinished(), notExposed)) {
		d.Fail(o.Path("timing_scope"), "%s timing has its own points and leaves backend points not_exposed", c.GetTimingScope())
	}
}
