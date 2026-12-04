package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqValidationBatchTableName, xatu.Event_OTEL_PQ_VALIDATION_BATCH, func() route.ColumnarBatch { return newotelPqValidationBatchBatch() })
}

func (b *otelPqValidationBatchBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqValidationBatch()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	appendPQRef(p.GetBatch(), &b.BatchProcessID, &b.BatchID)
	appendPQPoint(p.GetQueued(), b.QueuedDateTime, b.QueuedMonoNs, &b.QueuedProcessID, &b.QueuedMissing)
	appendPQPoint(p.GetStarted(), b.StartedDateTime, b.StartedMonoNs, &b.StartedProcessID, &b.StartedMissing)
	appendPQPoint(p.GetFinished(), b.FinishedDateTime, b.FinishedMonoNs, &b.FinishedProcessID, &b.FinishedMissing)
	appendPQRefs(p.GetMembers(), b.MembersProcessID, b.MembersID)
	b.MemberCount.Append(p.GetMemberCount().GetValue())
	b.Outcome.Append(p.GetOutcome())
	b.ProofVerifyNs.Append(nullUInt(p.GetProofVerifyNs()))
	b.ProofVerifyScope.Append(p.GetProofVerifyScope())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
