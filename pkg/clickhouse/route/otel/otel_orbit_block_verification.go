package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelOrbitBlockVerificationTableName, xatu.Event_OTEL_ORBIT_BLOCK_VERIFICATION, func() route.ColumnarBatch {
		return newotelOrbitBlockVerificationBatch()
	})
}

func (b *otelOrbitBlockVerificationBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelOrbitBlockVerification()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.AttemptProcessID.Append(p.GetAttempt().GetProcessId())
	b.AttemptID.Append(p.GetAttempt().GetId())
	b.Slot.Append(p.GetSlot().GetValue())
	b.BlockRoot.Append(nullFixed(p.GetBlockRoot().GetRoot()))
	b.BlockRootMissing.Append(nullString(p.GetBlockRoot().GetMissing()))
	b.ClProcessingProcessID.Append(nullString(p.GetClProcessing().GetReference().GetProcessId()))
	b.ClProcessingID.Append(nullString(p.GetClProcessing().GetReference().GetId()))
	b.ClProcessingMissing.Append(nullString(p.GetClProcessing().GetMissing()))
	b.ClosedDateTime.Append(route.TelemetryTime(p.GetClosed().GetAt().GetUnixNs()))
	b.ClosedMonoNs.Append(p.GetClosed().GetAt().GetMonoNs().GetValue())
	b.ClosedProcessID.Append(p.GetClosed().GetAt().GetProcessId())
	b.ClosedCause.Append(p.GetClosed().GetCause())
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	b.ErrorType.Append(nullString(p.GetErrorType()))
	b.StartedDateTime.Append(nullDateTime(p.GetStarted().GetTime().GetUnixNs()))
	b.StartedMonoNs.Append(nullUInt(p.GetStarted().GetTime().GetMonoNs()))
	b.StartedProcessID.Append(nullString(p.GetStarted().GetTime().GetProcessId()))
	b.StartedMissing.Append(nullString(p.GetStarted().GetMissing()))
	b.FinishedDateTime.Append(nullDateTime(p.GetFinished().GetTime().GetUnixNs()))
	b.FinishedMonoNs.Append(nullUInt(p.GetFinished().GetTime().GetMonoNs()))
	b.FinishedProcessID.Append(nullString(p.GetFinished().GetTime().GetProcessId()))
	b.FinishedMissing.Append(nullString(p.GetFinished().GetMissing()))
	b.CountsCoverage.Append(p.GetCountsCoverage())
	b.InputSignatures.Append(nullUInt(p.GetInputSignatures().GetCount()))
	b.InputSignaturesMissing.Append(nullString(p.GetInputSignatures().GetMissing()))
	b.FreshVerifications.Append(nullUInt(p.GetFreshVerifications().GetCount()))
	b.FreshVerificationsMissing.Append(nullString(p.GetFreshVerifications().GetMissing()))
	b.CacheHits.Append(nullUInt(p.GetCacheHits().GetCount()))
	b.CacheHitsMissing.Append(nullString(p.GetCacheHits().GetMissing()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
