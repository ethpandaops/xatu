package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClObjectStageTableName, xatu.Event_OTEL_CL_OBJECT_STAGE, func() route.ColumnarBatch { return newotelClObjectStageBatch() })
}

func (b *otelClObjectStageBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClObjectStage()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.StageID.Append(p.GetStageId())
	b.ObjectKind.Append(p.GetObjectKind())
	(&clObjectColumns{&b.ObjectMissing, b.ObjectSlot, b.ObjectBeaconBlockRoot, b.ObjectProposerIndex, b.ObjectBuilderIndex, b.ObjectExecutionBlockHash, b.ObjectSignedEnvelopeRoot}).append(p.GetObject())
	appendCLMessage(p.GetMessage(), &b.MessageTopic, &b.MessageGossipID, &b.MessageMissing)
	b.RelatedReceiptID.Append(p.GetRelatedReceiptId())
	b.RelatedReceiptMissing.Append(p.GetRelatedReceiptMissing())
	b.RelatedAttemptID.Append(p.GetRelatedAttemptId())
	b.RelatedAttemptMissing.Append(p.GetRelatedAttemptMissing())
	b.Stage.Append(p.GetStage())
	appendCLTime(p.GetObserved(), &b.ObservedDateTime, &b.ObservedMonoNs)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
