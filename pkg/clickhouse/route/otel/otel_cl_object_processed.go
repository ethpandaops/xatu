package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClObjectProcessedTableName, xatu.Event_OTEL_CL_OBJECT_PROCESSED, func() route.ColumnarBatch { return newotelClObjectProcessedBatch() })
}

func (b *otelClObjectProcessedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClObjectProcessed()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.AttemptID.Append(p.GetAttemptId())
	b.ReceiptID.Append(p.GetReceiptId())
	b.ObjectKind.Append(p.GetObjectKind())
	(&clObjectColumns{&b.ObjectMissing, b.ObjectSlot, b.ObjectBeaconBlockRoot, b.ObjectProposerIndex, b.ObjectBuilderIndex, b.ObjectExecutionBlockHash, b.ObjectSignedEnvelopeRoot}).append(p.GetObject())
	appendCLMessage(p.GetMessage(), &b.MessageTopic, &b.MessageGossipID, &b.MessageMissing)
	b.AdmittedDateTime.Append(nullDateTime(p.GetAdmitted().GetUnixNs()))
	b.AdmittedMonoNs.Append(nullUInt(p.GetAdmitted().GetMonoNs()))
	appendCLPoint(p.GetDecodeStarted(), b.DecodeStartedDateTime, b.DecodeStartedMonoNs, &b.DecodeStartedMissing)
	appendCLPoint(p.GetDecodeFinished(), b.DecodeFinishedDateTime, b.DecodeFinishedMonoNs, &b.DecodeFinishedMissing)
	appendCLPoint(p.GetValidationStarted(), b.ValidationStartedDateTime, b.ValidationStartedMonoNs, &b.ValidationStartedMissing)
	appendCLPoint(p.GetValidationFinished(), b.ValidationFinishedDateTime, b.ValidationFinishedMonoNs, &b.ValidationFinishedMissing)
	b.TerminalDateTime.Append(nullDateTime(p.GetTerminal().GetUnixNs()))
	b.TerminalMonoNs.Append(nullUInt(p.GetTerminal().GetMonoNs()))
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	appendCLPoint(p.GetImported(), b.ReadinessImportedDateTime, b.ReadinessImportedMonoNs, &b.ReadinessImportedMissing)
	appendCLPoint(p.GetPayloadAvailable(), b.ReadinessPayloadAvailableDateTime, b.ReadinessPayloadAvailableMonoNs, &b.ReadinessPayloadAvailableMissing)
	appendCLPoint(p.GetExecutionValidated(), b.ReadinessExecutionValidatedDateTime, b.ReadinessExecutionValidatedMonoNs, &b.ReadinessExecutionValidatedMissing)
	b.ReadinessExecutionStatus.Append(p.GetExecutionStatus())
	b.ReceiptMissing.Append(nullString(p.GetReceiptMissing()))
	b.SubmittedDateTime.Append(nullDateTime(p.GetSubmitted().GetTime().GetUnixNs()))
	b.SubmittedMonoNs.Append(nullUInt(p.GetSubmitted().GetTime().GetMonoNs()))
	b.SubmittedMissing.Append(nullString(p.GetSubmitted().GetMissing()))
	b.AdmissionOutcome.Append(nullString(p.GetAdmission().GetOutcome()))
	b.AdmissionDateTime.Append(nullDateTime(p.GetAdmission().GetAt().GetTime().GetUnixNs()))
	b.AdmissionMonoNs.Append(nullUInt(p.GetAdmission().GetAt().GetTime().GetMonoNs()))
	b.AdmissionMissing.Append(nullString(p.GetAdmission().GetAt().GetMissing()))
	b.AdmissionReason.Append(nullString(p.GetAdmission().GetReason()))
	b.ClosedDateTime.Append(nullDateTime(p.GetClosed().GetAt().GetUnixNs()))
	b.ClosedMonoNs.Append(nullUInt(p.GetClosed().GetAt().GetMonoNs()))
	b.ClosedCause.Append(nullString(p.GetClosed().GetCause()))
	b.ReadinessGapImport.Append(nullString(p.GetImportGap()))
	b.ReadinessGapDataAvailability.Append(nullString(p.GetDataAvailabilityGap()))
	b.ReadinessGapExecution.Append(nullString(p.GetExecutionGap()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
