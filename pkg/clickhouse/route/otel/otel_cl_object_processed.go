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
	appendCLTime(p.GetAdmitted(), &b.AdmittedDateTime, &b.AdmittedMonoNs)
	appendCLPoint(p.GetDecodeStarted(), b.DecodeStartedDateTime, b.DecodeStartedMonoNs, &b.DecodeStartedMissing)
	appendCLPoint(p.GetDecodeFinished(), b.DecodeFinishedDateTime, b.DecodeFinishedMonoNs, &b.DecodeFinishedMissing)
	appendCLPoint(p.GetValidationStarted(), b.ValidationStartedDateTime, b.ValidationStartedMonoNs, &b.ValidationStartedMissing)
	appendCLPoint(p.GetValidationFinished(), b.ValidationFinishedDateTime, b.ValidationFinishedMonoNs, &b.ValidationFinishedMissing)
	appendCLTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	appendCLPoint(p.GetImported(), b.ReadinessImportedDateTime, b.ReadinessImportedMonoNs, &b.ReadinessImportedMissing)
	appendCLPoint(p.GetPayloadAvailable(), b.ReadinessPayloadAvailableDateTime, b.ReadinessPayloadAvailableMonoNs, &b.ReadinessPayloadAvailableMissing)
	appendCLPoint(p.GetExecutionValidated(), b.ReadinessExecutionValidatedDateTime, b.ReadinessExecutionValidatedMonoNs, &b.ReadinessExecutionValidatedMissing)
	b.ReadinessExecutionStatus.Append(p.GetExecutionStatus())

	b.appendMetadata(event)
	b.rows++

	return nil
}
