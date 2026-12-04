package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqDutyScheduledTableName, xatu.Event_OTEL_PQ_DUTY_SCHEDULED, func() route.ColumnarBatch { return newotelPqDutyScheduledBatch() })
}

func (b *otelPqDutyScheduledBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqDutyScheduled()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	appendPQRef(p.GetDuty(), &b.DutyProcessID, &b.DutyID)
	b.Revision.Append(p.GetRevision().GetValue())
	b.Kind.Append(p.GetKind())
	b.Slot.Append(p.GetSlot().GetValue())
	appendPQTime(p.GetKnown(), &b.KnownDateTime, &b.KnownMonoNs, &b.KnownProcessID)
	b.CollectionDateTime.Append(nullDateTime(p.GetCollectionUnixNs()))
	b.BroadcastDateTime.Append(nullDateTime(p.GetBroadcastUnixNs()))
	b.ProposalDateTime.Append(nullDateTime(p.GetProposalUnixNs()))
	b.ScheduledPublishDateTime.Append(nullDateTime(p.GetScheduledPublishUnixNs()))
	b.AggregatorPosition.Append(nullUInt(p.GetAggregatorPosition()))
	b.CommitteeIndex.Append(nullUInt(p.GetCommitteeIndex()))
	b.CommitteeMembers.Append(nullUInt(p.GetCommitteeMembers()))
	b.CommitteesPerSlot.Append(nullUInt(p.GetCommitteesPerSlot()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
