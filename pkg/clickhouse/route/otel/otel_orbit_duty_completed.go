package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelOrbitDutyCompletedTableName, xatu.Event_OTEL_ORBIT_DUTY_COMPLETED, func() route.ColumnarBatch {
		return newotelOrbitDutyCompletedBatch()
	})
}

func (b *otelOrbitDutyCompletedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelOrbitDutyCompleted()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.DutyProcessID.Append(p.GetDuty().GetProcessId())
	b.DutyID.Append(p.GetDuty().GetId())
	b.Revision.Append(p.GetRevision().GetValue())
	b.Slot.Append(p.GetSlot().GetValue())
	b.ProposerIndex.Append(p.GetProposerIndex().GetValue())
	b.ClosedDateTime.Append(route.TelemetryTime(p.GetClosed().GetAt().GetUnixNs()))
	b.ClosedMonoNs.Append(p.GetClosed().GetAt().GetMonoNs().GetValue())
	b.ClosedProcessID.Append(p.GetClosed().GetAt().GetProcessId())
	b.ClosedCause.Append(p.GetClosed().GetCause())
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	b.ErrorType.Append(nullString(p.GetErrorType()))
	b.ProposalAttemptProcessID.Append(nullString(p.GetProposalAttempt().GetReference().GetProcessId()))
	b.ProposalAttemptID.Append(nullString(p.GetProposalAttempt().GetReference().GetId()))
	b.ProposalAttemptMissing.Append(nullString(p.GetProposalAttempt().GetMissing()))
	b.BlockRoot.Append(nullFixed(p.GetBlockRoot().GetRoot()))
	b.BlockRootMissing.Append(nullString(p.GetBlockRoot().GetMissing()))
	b.ClPublicationProcessID.Append(nullString(p.GetClPublication().GetReference().GetProcessId()))
	b.ClPublicationID.Append(nullString(p.GetClPublication().GetReference().GetId()))
	b.ClPublicationMissing.Append(nullString(p.GetClPublication().GetMissing()))
	b.PublishedAtDateTime.Append(nullDateTime(p.GetPublishedAt().GetTime().GetUnixNs()))
	b.PublishedAtMonoNs.Append(nullUInt(p.GetPublishedAt().GetTime().GetMonoNs()))
	b.PublishedAtProcessID.Append(nullString(p.GetPublishedAt().GetTime().GetProcessId()))
	b.PublishedAtMissing.Append(nullString(p.GetPublishedAt().GetMissing()))
	b.DeadlineDateTime.Append(nullDateTime(p.GetDeadlineUnixNs()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
