package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClObjectPublishedTableName, xatu.Event_OTEL_CL_OBJECT_PUBLISHED, func() route.ColumnarBatch { return newotelClObjectPublishedBatch() })
}

func (b *otelClObjectPublishedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClObjectPublished()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.PublicationID.Append(p.GetPublicationId())
	b.ObjectKind.Append(p.GetObjectKind())
	(&clObjectColumns{&b.ObjectMissing, b.ObjectSlot, b.ObjectBeaconBlockRoot, b.ObjectProposerIndex, b.ObjectBuilderIndex, b.ObjectExecutionBlockHash, b.ObjectSignedEnvelopeRoot}).append(p.GetObject())
	appendCLMessage(p.GetMessage(), &b.MessageTopic, &b.MessageGossipID, &b.MessageMissing)
	b.Role.Append(p.GetRole())
	b.OriginBasis.Append(p.GetOriginBasis())
	b.OriginReference.Append(p.GetOriginReference())
	appendCLTime(p.GetHandoff(), &b.HandoffDateTime, &b.HandoffMonoNs)
	appendCLPoint(p.GetInvoked(), b.InvokedDateTime, b.InvokedMonoNs, &b.InvokedMissing)
	appendCLPoint(p.GetReturned(), b.ReturnedDateTime, b.ReturnedMonoNs, &b.ReturnedMissing)
	appendCLTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())

	b.appendMetadata(event)
	b.rows++

	return nil
}
