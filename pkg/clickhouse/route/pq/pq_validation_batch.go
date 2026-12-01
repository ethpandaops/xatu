package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqValidationBatchTableName, xatu.Event_PQ_VALIDATION_BATCH, func() route.ColumnarBatch { return newpqValidationBatchBatch() })
}

func (b *pqValidationBatchBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqValidationBatch()
	if err := validate(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	appendEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	appendRef(p.GetBatch(), &b.BatchProcessID, &b.BatchID)
	appendPoint(p.GetQueued(), b.QueuedDateTime, b.QueuedMonoNs, &b.QueuedProcessID, &b.QueuedMissing)
	appendPoint(p.GetStarted(), b.StartedDateTime, b.StartedMonoNs, &b.StartedProcessID, &b.StartedMissing)
	appendPoint(p.GetFinished(), b.FinishedDateTime, b.FinishedMonoNs, &b.FinishedProcessID, &b.FinishedMissing)
	appendRefs(p.GetMembers(), b.MembersProcessID, b.MembersID)
	b.MemberCount.Append(p.GetMemberCount().GetValue())
	b.Outcome.Append(p.GetOutcome())
	b.ProofVerifyNs.Append(nullUInt(p.GetProofVerifyNs()))
	b.ProofVerifyScope.Append(p.GetProofVerifyScope())

	b.appendMetadata(event)
	b.rows++

	return nil
}
