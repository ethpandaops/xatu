package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqDutyCompletedTableName, xatu.Event_OTEL_PQ_DUTY_COMPLETED, func() route.ColumnarBatch { return newotelPqDutyCompletedBatch() })
}

func (b *otelPqDutyCompletedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqDutyCompleted()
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
	appendPQTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs, &b.TerminalProcessID)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())

	if p.GetEnvelope().GetSchemaVersion() == "eth.telemetry/0.3" {
		b.Late.Append(chproto.NewNullable(p.GetLate()))
	} else {
		b.Late.Append(chproto.Nullable[bool]{})
	}

	b.DeadlineDateTime.Append(nullDateTime(p.GetDeadlineUnixNs()))
	appendPQPoint(p.GetCollectionClosed(), b.CollectionClosedDateTime, b.CollectionClosedMonoNs, &b.CollectionClosedProcessID, &b.CollectionClosedMissing)
	b.AvailableSigners.Append(nullUInt(p.GetAvailableSigners()))
	b.SelectedSigners.Append(nullUInt(p.GetSelectedSigners()))
	appendPQPoint(p.GetSelectionTime(), b.SelectionTimeDateTime, b.SelectionTimeMonoNs, &b.SelectionTimeProcessID, &b.SelectionTimeMissing)
	b.ParentRoot.Append(nullFixed(p.GetParentRoot()))
	appendPQRefs(p.GetSelectedOperations().GetRefs(), b.SelectedOperationsProcessID, b.SelectedOperationsID)
	b.SelectedOperationsPresent.Append(p.GetSelectedOperations() != nil)

	messages := p.GetReusedMessages().GetMessages()
	topics := make([]string, len(messages))
	gossipIDs := make([]string, len(messages))

	for i, m := range messages {
		topics[i] = m.GetTopic()
		gossipIDs[i] = m.GetGossipId()
	}

	b.ReusedMessagesTopic.Append(topics)
	b.ReusedMessagesGossipID.Append(gossipIDs)
	b.ReusedMessagesPresent.Append(p.GetReusedMessages() != nil)
	appendPQRef(p.GetPublication(), &b.PublicationProcessID, &b.PublicationID)
	appendPQPoint(p.GetPublishedAt(), b.PublishedAtDateTime, b.PublishedAtMonoNs, &b.PublishedAtProcessID, &b.PublishedAtMissing)
	b.AttestationRecords.Append(nullUInt(p.GetAttestationRecords()))

	claims := p.GetClaimsBySlot().GetSlotClaims()
	slots := make([]uint64, len(claims))
	counts := make([]uint64, len(claims))

	for i, c := range claims {
		slots[i] = c.GetSlot().GetValue()
		counts[i] = c.GetClaims().GetValue()
	}

	b.ClaimsBySlotSlot.Append(slots)
	b.ClaimsBySlotClaims.Append(counts)
	b.ClaimsBySlotPresent.Append(p.GetClaimsBySlot() != nil)

	b.appendMetadata(event)
	b.rows++

	return nil
}
