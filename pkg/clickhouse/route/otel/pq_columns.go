package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
)

func appendPQTime(t *pq.Time, at *chproto.ColDateTime64, mono *chproto.ColUInt64, process *chproto.ColStr) {
	at.Append(route.TelemetryTime(t.GetUnixNs()))
	mono.Append(t.GetMonoNs().GetValue())
	process.Append(t.GetProcessId())
}

func appendPQPoint(p *pq.Point, at *chproto.ColNullable[time.Time], mono *chproto.ColNullable[uint64], process, missing *chproto.ColStr) {
	if t := p.GetTime(); t != nil {
		at.Append(chproto.NewNullable(route.TelemetryTime(t.GetUnixNs())))
		mono.Append(nullUInt(t.GetMonoNs()))
	} else {
		at.Append(chproto.Nullable[time.Time]{})
		mono.Append(chproto.Nullable[uint64]{})
	}

	process.Append(p.GetTime().GetProcessId())
	missing.Append(p.GetMissing())
}

func appendPQNullablePoint(p *pq.Point, at *chproto.ColNullable[time.Time], mono *chproto.ColNullable[uint64], process, missing *chproto.ColNullable[string]) {
	at.Append(nullDateTime(p.GetTime().GetUnixNs()))
	mono.Append(nullUInt(p.GetTime().GetMonoNs()))
	process.Append(nullString(p.GetTime().GetProcessId()))
	missing.Append(nullString(p.GetMissing()))
}

func appendPQRef(r *pq.Ref, process, id *chproto.ColStr) {
	process.Append(r.GetProcessId())
	id.Append(r.GetId())
}

func appendPQRefs(refs []*pq.Ref, process, id *chproto.ColArr[string]) {
	processes := make([]string, len(refs))
	ids := make([]string, len(refs))

	for i, r := range refs {
		processes[i] = r.GetProcessId()
		ids[i] = r.GetId()
	}

	process.Append(processes)
	id.Append(ids)
}

type pqVoteColumns struct {
	metadataStatus        *chproto.ColStr
	slot                  *chproto.ColNullable[uint64]
	committeeIndex        *chproto.ColNullable[uint64]
	committeeIndexMissing *chproto.ColStr
	attestationDataRoot   *chproto.ColNullable[[]byte]
	signers               *chproto.ColNullable[uint64]
	bitLength             *chproto.ColNullable[uint64]
	ssz                   *chproto.ColNullable[string]
	bitsMissing           *chproto.ColStr
	committeeMembers      *chproto.ColNullable[uint64]
	committeeStateRoot    *chproto.ColNullable[[]byte]
	committeeMissing      *chproto.ColStr
	sszBytes              *chproto.ColNullable[uint64]
	compressedBytes       *chproto.ColNullable[uint64]
	proofBytes            *chproto.ColNullable[uint64]
}

func (c *pqVoteColumns) append(status string, v *pq.Vote, s *pq.Sizes) {
	c.metadataStatus.Append(status)
	c.slot.Append(nullUInt(v.GetSlot()))
	c.committeeIndex.Append(nullUInt(v.GetCommitteeIndex()))
	c.committeeIndexMissing.Append(v.GetCommitteeIndexMissing())
	c.attestationDataRoot.Append(nullFixed(v.GetAttestationDataRoot()))
	c.signers.Append(nullUInt(v.GetSigners()))
	c.bitLength.Append(nullUInt(v.GetAggregationBits().GetBitLength()))
	c.ssz.Append(nullString(v.GetAggregationBits().GetSsz()))
	c.bitsMissing.Append(v.GetAggregationBits().GetMissing())
	c.committeeMembers.Append(nullUInt(v.GetCommittee().GetMembers()))
	c.committeeStateRoot.Append(nullFixed(v.GetCommittee().GetStateRoot()))
	c.committeeMissing.Append(v.GetCommittee().GetMissing())
	c.sszBytes.Append(nullUInt(s.GetSszBytes()))
	c.compressedBytes.Append(nullUInt(s.GetCompressedPayloadBytes()))
	c.proofBytes.Append(nullUInt(s.GetProofBytes()))
}

type pqWorkloadColumns struct {
	kind, purpose                                       *chproto.ColStr
	committeeIndex, committeesPerSlot, committeeMembers *chproto.ColNullable[uint64]
	signatures, proposalSlot, voteSlot                  *chproto.ColNullable[uint64]
	voteSlots                                           *chproto.ColArr[uint64]
	voteSlotsPresent                                    *chproto.ColBool
	inputProofs, inputMessages, rawSignatures           *chproto.ColNullable[uint64]
	sequenceProcess, sequenceID                         *chproto.ColStr
	attemptIndex                                        *chproto.ColNullable[uint64]
	baselineProcess, baselineID                         *chproto.ColStr
	planProcess, planID                                 *chproto.ColStr
	planCallIndex                                       *chproto.ColNullable[uint64]
	retainedProcess, retainedID                         *chproto.ColStr
}

func (c *pqWorkloadColumns) append(w *pq.Workload) {
	c.kind.Append(w.GetKind())
	c.purpose.Append(w.GetPurpose())
	c.committeeIndex.Append(nullUInt(w.GetCommitteeIndex()))
	c.committeesPerSlot.Append(nullUInt(w.GetCommitteesPerSlot()))
	c.committeeMembers.Append(nullUInt(w.GetCommitteeMembers()))
	c.signatures.Append(nullUInt(w.GetSignatures()))
	c.proposalSlot.Append(nullUInt(w.GetProposalSlot()))
	c.voteSlot.Append(nullUInt(w.GetVoteSlot()))
	c.voteSlots.Append(append([]uint64{}, w.GetVoteSlots().GetSlots()...))
	c.voteSlotsPresent.Append(w.GetVoteSlots() != nil)
	c.inputProofs.Append(nullUInt(w.GetInputProofs()))
	c.inputMessages.Append(nullUInt(w.GetInputMessages()))
	c.rawSignatures.Append(nullUInt(w.GetRawSignatures()))
	appendPQRef(w.GetSequence(), c.sequenceProcess, c.sequenceID)
	c.attemptIndex.Append(nullUInt(w.GetAttemptIndex()))
	appendPQRef(w.GetBaseline(), c.baselineProcess, c.baselineID)
	appendPQRef(w.GetPlan(), c.planProcess, c.planID)
	c.planCallIndex.Append(nullUInt(w.GetPlanCallIndex()))
	appendPQRef(w.GetPreviousRetainedResult(), c.retainedProcess, c.retainedID)
}

type pqSubmissionColumns struct {
	sampledAt      *chproto.ColNullable[time.Time]
	sampledMono    *chproto.ColNullable[uint64]
	sampledProcess *chproto.ColStr
	pool           *chproto.ColStr
	active, queued *chproto.ColNullable[uint64]
}

func (c *pqSubmissionColumns) append(s *pq.SubmissionConcurrency) {
	c.sampledAt.Append(nullDateTime(s.GetSampled().GetUnixNs()))
	c.sampledMono.Append(nullUInt(s.GetSampled().GetMonoNs()))
	c.sampledProcess.Append(s.GetSampled().GetProcessId())
	c.pool.Append(s.GetPool())
	c.active.Append(nullUInt(s.GetActiveJobsExcludingSelf()))
	c.queued.Append(nullUInt(s.GetQueuedJobsExcludingSelf()))
}

type pqTrafficArrays struct {
	payloadBytes  []chproto.Nullable[uint64]
	messageCopies []chproto.Nullable[uint64]
	missing       []string
}

func newPQTrafficArrays(n int) *pqTrafficArrays {
	return &pqTrafficArrays{
		payloadBytes:  make([]chproto.Nullable[uint64], n),
		messageCopies: make([]chproto.Nullable[uint64], n),
		missing:       make([]string, n),
	}
}

func (a *pqTrafficArrays) set(i int, c *pq.TrafficCounts) {
	a.payloadBytes[i] = nullUInt(c.GetPayloadBytes())
	a.messageCopies[i] = nullUInt(c.GetMessageCopies())
	a.missing[i] = c.GetMissing()
}

func wapCounts(values []uint32) []uint16 {
	counts := make([]uint16, len(values))
	for i, value := range values {
		counts[i] = uint16(value) //nolint:gosec // Sentry bounds WAP counts to UInt16.
	}

	return counts
}
