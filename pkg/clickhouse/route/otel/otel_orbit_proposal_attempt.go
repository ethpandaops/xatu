package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelOrbitProposalAttemptTableName, xatu.Event_OTEL_ORBIT_PROPOSAL_ATTEMPT, func() route.ColumnarBatch {
		return newotelOrbitProposalAttemptBatch()
	})
}

func (b *otelOrbitProposalAttemptBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelOrbitProposalAttempt()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.AttemptProcessID.Append(p.GetAttempt().GetProcessId())
	b.AttemptID.Append(p.GetAttempt().GetId())
	b.DutyProcessID.Append(nullString(p.GetDuty().GetDuty().GetProcessId()))
	b.DutyID.Append(nullString(p.GetDuty().GetDuty().GetId()))
	b.DutyMissing.Append(nullString(p.GetDuty().GetMissing()))
	b.DutyRevision.Append(nullUInt(p.GetDuty().GetRevision()))
	b.Slot.Append(p.GetSlot().GetValue())
	b.ProposerIndex.Append(p.GetProposerIndex().GetValue())
	b.ClosedDateTime.Append(route.TelemetryTime(p.GetClosed().GetAt().GetUnixNs()))
	b.ClosedMonoNs.Append(p.GetClosed().GetAt().GetMonoNs().GetValue())
	b.ClosedProcessID.Append(p.GetClosed().GetAt().GetProcessId())
	b.ClosedCause.Append(p.GetClosed().GetCause())
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	b.ErrorType.Append(nullString(p.GetErrorType()))
	b.ParentRoot.Append(nullFixed(p.GetParentRoot().GetRoot()))
	b.ParentRootMissing.Append(nullString(p.GetParentRoot().GetMissing()))
	b.CandidateRoot.Append(nullFixed(p.GetCandidateRoot().GetRoot()))
	b.CandidateRootMissing.Append(nullString(p.GetCandidateRoot().GetMissing()))
	b.PackingSelectionCutDateTime.Append(nullDateTime(p.GetPacking().GetSelectionCut().GetTime().GetUnixNs()))
	b.PackingSelectionCutMonoNs.Append(nullUInt(p.GetPacking().GetSelectionCut().GetTime().GetMonoNs()))
	b.PackingSelectionCutProcessID.Append(nullString(p.GetPacking().GetSelectionCut().GetTime().GetProcessId()))
	b.PackingSelectionCutMissing.Append(nullString(p.GetPacking().GetSelectionCut().GetMissing()))
	b.PackingStartedDateTime.Append(nullDateTime(p.GetPacking().GetStarted().GetTime().GetUnixNs()))
	b.PackingStartedMonoNs.Append(nullUInt(p.GetPacking().GetStarted().GetTime().GetMonoNs()))
	b.PackingStartedProcessID.Append(nullString(p.GetPacking().GetStarted().GetTime().GetProcessId()))
	b.PackingStartedMissing.Append(nullString(p.GetPacking().GetStarted().GetMissing()))
	b.PackingFinishedDateTime.Append(nullDateTime(p.GetPacking().GetFinished().GetTime().GetUnixNs()))
	b.PackingFinishedMonoNs.Append(nullUInt(p.GetPacking().GetFinished().GetTime().GetMonoNs()))
	b.PackingFinishedProcessID.Append(nullString(p.GetPacking().GetFinished().GetTime().GetProcessId()))
	b.PackingFinishedMissing.Append(nullString(p.GetPacking().GetFinished().GetMissing()))
	b.PackingOutcome.Append(p.GetPacking().GetOutcome())
	b.PackingEligibleScope.Append(p.GetPacking().GetEligible().GetScope())
	b.PackingEligibleCore.Append(nullUInt(p.GetPacking().GetEligible().GetCore().GetCount()))
	b.PackingEligibleCoreMissing.Append(nullString(p.GetPacking().GetEligible().GetCore().GetMissing()))
	b.PackingEligibleOrbit.Append(nullUInt(p.GetPacking().GetEligible().GetOrbit().GetCount()))
	b.PackingEligibleOrbitMissing.Append(nullString(p.GetPacking().GetEligible().GetOrbit().GetMissing()))
	b.PackingSelectedCore.Append(nullUInt(p.GetPacking().GetSelected().GetCore().GetCount()))
	b.PackingSelectedCoreMissing.Append(nullString(p.GetPacking().GetSelected().GetCore().GetMissing()))
	b.PackingSelectedOrbit.Append(nullUInt(p.GetPacking().GetSelected().GetOrbit().GetCount()))
	b.PackingSelectedOrbitMissing.Append(nullString(p.GetPacking().GetSelected().GetOrbit().GetMissing()))
	b.PackingAttesterSlashingSelected.Append(nullUInt(p.GetPacking().GetAttesterSlashing().GetSelected().GetCount()))
	b.PackingAttesterSlashingSelectedMissing.Append(nullString(p.GetPacking().GetAttesterSlashing().GetSelected().GetMissing()))
	b.PackingAttesterSlashingReserved.Append(nullUInt(p.GetPacking().GetAttesterSlashing().GetReserved().GetCount()))
	b.PackingAttesterSlashingReservedMissing.Append(nullString(p.GetPacking().GetAttesterSlashing().GetReserved().GetMissing()))
	b.PackingOrdinaryLimit.Append(nullUInt(p.GetPacking().GetOrdinaryLimit().GetCount()))
	b.PackingOrdinaryLimitMissing.Append(nullString(p.GetPacking().GetOrdinaryLimit().GetMissing()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
