package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqOperationCompletedTableName, xatu.Event_PQ_OPERATION_COMPLETED, func() route.ColumnarBatch { return newpqOperationCompletedBatch() })
}

func (b *pqOperationCompletedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqOperationCompleted()
	if err := validate(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	appendEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	appendRef(p.GetOperation(), &b.OperationProcessID, &b.OperationID)
	appendRef(p.GetDuty(), &b.DutyProcessID, &b.DutyID)
	b.DutyRevision.Append(nullUInt(p.GetDutyRevision()))
	(&workloadColumns{
		kind:              &b.WorkloadKind,
		purpose:           &b.WorkloadPurpose,
		committeeIndex:    b.WorkloadCommitteeIndex,
		committeesPerSlot: b.WorkloadCommitteesPerSlot,
		committeeMembers:  b.WorkloadCommitteeMembers,
		signatures:        b.WorkloadSignatures,
		proposalSlot:      b.WorkloadProposalSlot,
		voteSlot:          b.WorkloadVoteSlot,
		voteSlots:         b.WorkloadVoteSlots,
		voteSlotsPresent:  &b.WorkloadVoteSlotsPresent,
		inputProofs:       b.WorkloadInputProofs,
		inputMessages:     b.WorkloadInputMessages,
		rawSignatures:     b.WorkloadRawSignatures,
		sequenceProcess:   &b.WorkloadSequenceProcessID,
		sequenceID:        &b.WorkloadSequenceID,
		attemptIndex:      b.WorkloadAttemptIndex,
		baselineProcess:   &b.WorkloadBaselineProcessID,
		baselineID:        &b.WorkloadBaselineID,
		planProcess:       &b.WorkloadPlanProcessID,
		planID:            &b.WorkloadPlanID,
		planCallIndex:     b.WorkloadPlanCallIndex,
		retainedProcess:   &b.WorkloadPreviousRetainedResultProcessID,
		retainedID:        &b.WorkloadPreviousRetainedResultID,
	}).append(p.GetWorkload())
	appendTime(p.GetQueued(), &b.QueuedDateTime, &b.QueuedMonoNs, &b.QueuedProcessID)
	appendPoint(p.GetStarted(), b.StartedDateTime, b.StartedMonoNs, &b.StartedProcessID, &b.StartedMissing)
	appendPoint(p.GetBackendFinished(), b.BackendFinishedDateTime, b.BackendFinishedMonoNs, &b.BackendFinishedProcessID, &b.BackendFinishedMissing)
	appendPoint(p.GetReady(), b.ReadyDateTime, b.ReadyMonoNs, &b.ReadyProcessID, &b.ReadyMissing)
	appendTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs, &b.TerminalProcessID)
	b.TimingScope.Append(p.GetTimingScope())
	appendPoint(p.GetRpcStarted(), b.RPCStartedDateTime, b.RPCStartedMonoNs, &b.RPCStartedProcessID, &b.RPCStartedMissing)
	appendPoint(p.GetRpcFinished(), b.RPCFinishedDateTime, b.RPCFinishedMonoNs, &b.RPCFinishedProcessID, &b.RPCFinishedMissing)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	b.OutputProofBytes.Append(nullUInt(p.GetOutputProofBytes()))

	claims := p.GetClaims()
	b.ClaimsInputSum.Append(nullUInt(claims.GetInputSum()))
	b.ClaimsInputUnique.Append(nullUInt(claims.GetInputUnique()))
	b.ClaimsBaselineUnique.Append(nullUInt(claims.GetBaselineUnique()))
	b.ClaimsOutputUnique.Append(nullUInt(claims.GetOutputUnique()))
	b.ClaimsAddedUnique.Append(nullUInt(claims.GetAddedUnique()))
	b.ClaimsPresent.Append(claims != nil)

	credited := p.GetCredited()
	b.CreditedParentRoot.Append(nullFixed(credited.GetParentRoot()))
	b.CreditedStateRoot.Append(nullFixed(credited.GetStateRoot()))
	b.CreditedDefinition.Append(credited.GetDefinition())
	b.CreditedUnit.Append(credited.GetUnit())
	b.CreditedBaseline.Append(nullUInt(credited.GetBaseline()))
	b.CreditedOutput.Append(nullUInt(credited.GetOutput()))

	b.ConcurrencyActiveJobsIncludingSelf.Append(nullUInt(p.GetConcurrency().GetActiveJobsIncludingSelf()))
	b.ConcurrencyQueuedJobsExcludingSelf.Append(nullUInt(p.GetConcurrency().GetQueuedJobsExcludingSelf()))
	b.ConcurrencyPool.Append(p.GetConcurrency().GetPool())
	appendPoint(p.GetCallerStarted(), b.CallerStartedDateTime, b.CallerStartedMonoNs, &b.CallerStartedProcessID, &b.CallerStartedMissing)
	appendPoint(p.GetCallerFinished(), b.CallerFinishedDateTime, b.CallerFinishedMonoNs, &b.CallerFinishedProcessID, &b.CallerFinishedMissing)
	appendPoint(p.GetWorkerStarted(), b.WorkerStartedDateTime, b.WorkerStartedMonoNs, &b.WorkerStartedProcessID, &b.WorkerStartedMissing)
	b.ReadyKind.Append(p.GetReadyKind())
	appendPoint(p.GetPlanReady(), b.PlanReadyDateTime, b.PlanReadyMonoNs, &b.PlanReadyProcessID, &b.PlanReadyMissing)
	(&submissionColumns{
		sampledAt:      b.SubmissionConcurrencySampledDateTime,
		sampledMono:    b.SubmissionConcurrencySampledMonoNs,
		sampledProcess: &b.SubmissionConcurrencySampledProcessID,
		pool:           &b.SubmissionConcurrencyPool,
		active:         b.SubmissionConcurrencyActiveJobsExcludingSelf,
		queued:         b.SubmissionConcurrencyQueuedJobsExcludingSelf,
	}).append(p.GetSubmissionConcurrency())

	b.appendMetadata(event)
	b.rows++

	return nil
}
