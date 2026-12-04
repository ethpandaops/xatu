package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqOperationAdmittedTableName, xatu.Event_OTEL_PQ_OPERATION_ADMITTED, func() route.ColumnarBatch { return newotelPqOperationAdmittedBatch() })
}

func (b *otelPqOperationAdmittedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqOperationAdmitted()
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
