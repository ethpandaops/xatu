package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqDutyScheduledTableName, xatu.Event_PQ_DUTY_SCHEDULED, func() route.ColumnarBatch { return newpqDutyScheduledBatch() })
}

func (b *pqDutyScheduledBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqDutyScheduled()
	if err := validate(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	appendEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	appendRef(p.GetDuty(), &b.DutyProcessID, &b.DutyID)
	b.Revision.Append(p.GetRevision().GetValue())
	b.Kind.Append(p.GetKind())
	b.Slot.Append(p.GetSlot().GetValue())
	appendTime(p.GetKnown(), &b.KnownDateTime, &b.KnownMonoNs, &b.KnownProcessID)
	b.CollectionDateTime.Append(nullDateTime(p.GetCollectionUnixNs()))
	b.BroadcastDateTime.Append(nullDateTime(p.GetBroadcastUnixNs()))
	b.ProposalDateTime.Append(nullDateTime(p.GetProposalUnixNs()))
	b.AggregatorPosition.Append(nullUInt(p.GetAggregatorPosition()))
	b.CommitteeIndex.Append(nullUInt(p.GetCommitteeIndex()))
	b.CommitteeMembers.Append(nullUInt(p.GetCommitteeMembers()))
	b.CommitteesPerSlot.Append(nullUInt(p.GetCommitteesPerSlot()))

	b.appendMetadata(event)
	b.rows++

	return nil
}
