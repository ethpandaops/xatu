package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelOrbitDutyScheduledTableName, xatu.Event_OTEL_ORBIT_DUTY_SCHEDULED, func() route.ColumnarBatch {
		return newotelOrbitDutyScheduledBatch()
	})
}

func (b *otelOrbitDutyScheduledBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelOrbitDutyScheduled()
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
	b.KnownDateTime.Append(route.TelemetryTime(p.GetKnown().GetUnixNs()))
	b.KnownMonoNs.Append(p.GetKnown().GetMonoNs().GetValue())
	b.KnownProcessID.Append(p.GetKnown().GetProcessId())
	b.ScheduledPublishDateTime.Append(route.TelemetryTime(p.GetScheduledPublishUnixNs()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
