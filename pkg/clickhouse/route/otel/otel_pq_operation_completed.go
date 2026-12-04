package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqOperationCompletedTableName, xatu.Event_OTEL_PQ_OPERATION_COMPLETED, func() route.ColumnarBatch { return newotelPqOperationCompletedBatch() })
}

func (b *otelPqOperationCompletedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqOperationCompleted()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	appendPQRef(p.GetOperation(), &b.OperationProcessID, &b.OperationID)
	appendPQRef(p.GetDuty(), &b.DutyProcessID, &b.DutyID)
	b.DutyRevision.Append(nullUInt(p.GetDutyRevision()))
	(&pqWorkloadColumns{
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
	appendPQTime(p.GetQueued(), &b.QueuedDateTime, &b.QueuedMonoNs, &b.QueuedProcessID)
	appendPQPoint(p.GetStarted(), b.StartedDateTime, b.StartedMonoNs, &b.StartedProcessID, &b.StartedMissing)
	appendPQPoint(p.GetBackendFinished(), b.BackendFinishedDateTime, b.BackendFinishedMonoNs, &b.BackendFinishedProcessID, &b.BackendFinishedMissing)
	appendPQPoint(p.GetReady(), b.ReadyDateTime, b.ReadyMonoNs, &b.ReadyProcessID, &b.ReadyMissing)
	appendPQTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs, &b.TerminalProcessID)
	b.TimingScope.Append(p.GetTimingScope())
	appendPQPoint(p.GetRpcStarted(), b.RPCStartedDateTime, b.RPCStartedMonoNs, &b.RPCStartedProcessID, &b.RPCStartedMissing)
	appendPQPoint(p.GetRpcFinished(), b.RPCFinishedDateTime, b.RPCFinishedMonoNs, &b.RPCFinishedProcessID, &b.RPCFinishedMissing)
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
	appendPQPoint(p.GetCallerStarted(), b.CallerStartedDateTime, b.CallerStartedMonoNs, &b.CallerStartedProcessID, &b.CallerStartedMissing)
	appendPQPoint(p.GetCallerFinished(), b.CallerFinishedDateTime, b.CallerFinishedMonoNs, &b.CallerFinishedProcessID, &b.CallerFinishedMissing)
	appendPQPoint(p.GetWorkerStarted(), b.WorkerStartedDateTime, b.WorkerStartedMonoNs, &b.WorkerStartedProcessID, &b.WorkerStartedMissing)
	b.ReadyKind.Append(p.GetReadyKind())
	appendPQPoint(p.GetPlanReady(), b.PlanReadyDateTime, b.PlanReadyMonoNs, &b.PlanReadyProcessID, &b.PlanReadyMissing)
	(&pqSubmissionColumns{
		sampledAt:      b.SubmissionConcurrencySampledDateTime,
		sampledMono:    b.SubmissionConcurrencySampledMonoNs,
		sampledProcess: &b.SubmissionConcurrencySampledProcessID,
		pool:           &b.SubmissionConcurrencyPool,
		active:         b.SubmissionConcurrencyActiveJobsExcludingSelf,
		queued:         b.SubmissionConcurrencyQueuedJobsExcludingSelf,
	}).append(p.GetSubmissionConcurrency())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
