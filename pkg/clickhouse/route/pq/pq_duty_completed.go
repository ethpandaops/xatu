package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqDutyCompletedTableName, xatu.Event_PQ_DUTY_COMPLETED, func() route.ColumnarBatch { return newpqDutyCompletedBatch() })
}

func (b *pqDutyCompletedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqDutyCompleted()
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
	appendTime(p.GetTerminal(), &b.TerminalDateTime, &b.TerminalMonoNs, &b.TerminalProcessID)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	b.Late.Append(p.GetLate())
	appendPoint(p.GetCollectionClosed(), b.CollectionClosedDateTime, b.CollectionClosedMonoNs, &b.CollectionClosedProcessID, &b.CollectionClosedMissing)
	b.AvailableSigners.Append(nullUInt(p.GetAvailableSigners()))
	b.SelectedSigners.Append(nullUInt(p.GetSelectedSigners()))
	appendPoint(p.GetSelectionTime(), b.SelectionTimeDateTime, b.SelectionTimeMonoNs, &b.SelectionTimeProcessID, &b.SelectionTimeMissing)
	b.ParentRoot.Append(nullFixed(p.GetParentRoot()))
	appendRefs(p.GetSelectedOperations().GetRefs(), b.SelectedOperationsProcessID, b.SelectedOperationsID)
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
	appendRef(p.GetPublication(), &b.PublicationProcessID, &b.PublicationID)
	appendPoint(p.GetPublishedAt(), b.PublishedAtDateTime, b.PublishedAtMonoNs, &b.PublishedAtProcessID, &b.PublishedAtMissing)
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
