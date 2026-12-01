package pq

import (
	"fmt"
	"math"
	"strings"
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/pq"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

type payload interface {
	proto.Message
	GetEnvelope() *telemetry.Envelope
}

func register(table route.TableName, eventName xatu.Event_Name, newBatch func() route.ColumnarBatch) {
	r, err := route.NewStaticRoute(table, []xatu.Event_Name{eventName}, newBatch)
	if err != nil {
		route.RecordError(err)

		return
	}

	if err := route.Register(r); err != nil {
		route.RecordError(err)
	}
}

func validate(event *xatu.DecoratedEvent, p payload) error {
	if event.GetEvent().GetDateTime() == nil {
		return fmt.Errorf("event without date_time: %w", route.ErrInvalidEvent)
	}

	if p.GetEnvelope().GetProcessId() == "" || p.GetEnvelope().GetEventSeq() == nil {
		return fmt.Errorf("%s without its telemetry envelope: %w", event.GetEvent().GetName(), route.ErrInvalidEvent)
	}

	if err := checkTimes(p.ProtoReflect()); err != nil {
		return fmt.Errorf("%s: %w: %w", event.GetEvent().GetName(), err, route.ErrInvalidEvent)
	}

	return nil
}

func checkTimes(m protoreflect.Message) error {
	var err error

	m.Range(func(fd protoreflect.FieldDescriptor, v protoreflect.Value) bool {
		switch {
		case fd.Kind() != protoreflect.MessageKind:
		case fd.IsList():
			for i := 0; i < v.List().Len() && err == nil; i++ {
				err = checkTimes(v.List().Get(i).Message())
			}
		case fd.Message().FullName() == "google.protobuf.UInt64Value":
			if strings.HasSuffix(string(fd.Name()), "unix_ns") && v.Message().Get(fd.Message().Fields().ByName("value")).Uint() > math.MaxInt64 {
				err = fmt.Errorf("%s is beyond the DateTime64(9) range", fd.Name())
			}
		default:
			err = checkTimes(v.Message())
		}

		return err == nil
	})

	return err
}

func nsTime(ns *wrapperspb.UInt64Value) time.Time {
	return time.Unix(0, int64(ns.GetValue())).UTC() //nolint:gosec // validate rejects values beyond int64
}

func appendEnvelope(e *telemetry.Envelope, node, service, process *chproto.ColStr, seq *chproto.ColUInt64, contextID, mode, version *chproto.ColStr) {
	node.Append(e.GetNodeId())
	service.Append(e.GetServiceName())
	process.Append(e.GetProcessId())
	seq.Append(e.GetEventSeq().GetValue())
	contextID.Append(e.GetContextId())
	mode.Append(e.GetMode())
	version.Append(e.GetSchemaVersion())
}

func appendTime(t *pq.Time, at *chproto.ColDateTime64, mono *chproto.ColUInt64, process *chproto.ColStr) {
	at.Append(nsTime(t.GetUnixNs()))
	mono.Append(t.GetMonoNs().GetValue())
	process.Append(t.GetProcessId())
}

func appendPoint(p *pq.Point, at *chproto.ColNullable[time.Time], mono *chproto.ColNullable[uint64], process, missing *chproto.ColStr) {
	if t := p.GetTime(); t != nil {
		at.Append(chproto.NewNullable(nsTime(t.GetUnixNs())))
		mono.Append(nullUInt(t.GetMonoNs()))
	} else {
		at.Append(chproto.Nullable[time.Time]{})
		mono.Append(chproto.Nullable[uint64]{})
	}

	process.Append(p.GetTime().GetProcessId())
	missing.Append(p.GetMissing())
}

func appendRef(r *pq.Ref, process, id *chproto.ColStr) {
	process.Append(r.GetProcessId())
	id.Append(r.GetId())
}

func appendRefs(refs []*pq.Ref, process, id *chproto.ColArr[string]) {
	processes := make([]string, len(refs))
	ids := make([]string, len(refs))

	for i, r := range refs {
		processes[i] = r.GetProcessId()
		ids[i] = r.GetId()
	}

	process.Append(processes)
	id.Append(ids)
}

func nullUInt(v *wrapperspb.UInt64Value) chproto.Nullable[uint64] {
	if v == nil {
		return chproto.Nullable[uint64]{}
	}

	return chproto.NewNullable(v.GetValue())
}

func nullDateTime(ns *wrapperspb.UInt64Value) chproto.Nullable[time.Time] {
	if ns == nil {
		return chproto.Nullable[time.Time]{}
	}

	return chproto.NewNullable(nsTime(ns))
}

func nullFixed(s string) chproto.Nullable[[]byte] {
	if s == "" {
		return chproto.Nullable[[]byte]{}
	}

	return chproto.NewNullable([]byte(s))
}

func nullString(s string) chproto.Nullable[string] {
	if s == "" {
		return chproto.Nullable[string]{}
	}

	return chproto.NewNullable(s)
}

type voteColumns struct {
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

func (c *voteColumns) append(status string, v *pq.Vote, s *pq.Sizes) {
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

type workloadColumns struct {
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

func (c *workloadColumns) append(w *pq.Workload) {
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
	appendRef(w.GetSequence(), c.sequenceProcess, c.sequenceID)
	c.attemptIndex.Append(nullUInt(w.GetAttemptIndex()))
	appendRef(w.GetBaseline(), c.baselineProcess, c.baselineID)
	appendRef(w.GetPlan(), c.planProcess, c.planID)
	c.planCallIndex.Append(nullUInt(w.GetPlanCallIndex()))
	appendRef(w.GetPreviousRetainedResult(), c.retainedProcess, c.retainedID)
}

type submissionColumns struct {
	sampledAt      *chproto.ColNullable[time.Time]
	sampledMono    *chproto.ColNullable[uint64]
	sampledProcess *chproto.ColStr
	pool           *chproto.ColStr
	active, queued *chproto.ColNullable[uint64]
}

func (c *submissionColumns) append(s *pq.SubmissionConcurrency) {
	c.sampledAt.Append(nullDateTime(s.GetSampled().GetUnixNs()))
	c.sampledMono.Append(nullUInt(s.GetSampled().GetMonoNs()))
	c.sampledProcess.Append(s.GetSampled().GetProcessId())
	c.pool.Append(s.GetPool())
	c.active.Append(nullUInt(s.GetActiveJobsExcludingSelf()))
	c.queued.Append(nullUInt(s.GetQueuedJobsExcludingSelf()))
}

type trafficArrays struct {
	payloadBytes  []chproto.Nullable[uint64]
	messageCopies []chproto.Nullable[uint64]
	missing       []string
}

func newTrafficArrays(n int) *trafficArrays {
	return &trafficArrays{
		payloadBytes:  make([]chproto.Nullable[uint64], n),
		messageCopies: make([]chproto.Nullable[uint64], n),
		missing:       make([]string, n),
	}
}

func (a *trafficArrays) set(i int, c *pq.TrafficCounts) {
	a.payloadBytes[i] = nullUInt(c.GetPayloadBytes())
	a.messageCopies[i] = nullUInt(c.GetMessageCopies())
	a.missing[i] = c.GetMissing()
}
