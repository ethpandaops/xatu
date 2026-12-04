package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqAggregatePublicationTableName, xatu.Event_OTEL_PQ_AGGREGATE_PUBLICATION, func() route.ColumnarBatch { return newotelPqAggregatePublicationBatch() })
}

func (b *otelPqAggregatePublicationBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqAggregatePublication()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	b.MessageGossipID.Append(nullString(p.GetMessage().GetGossipId()))
	appendPQRef(p.GetPublication(), &b.PublicationProcessID, &b.PublicationID)
	appendPQPoint(p.GetInvoked(), b.InvokedDateTime, b.InvokedMonoNs, &b.InvokedProcessID, &b.InvokedMissing)
	appendPQRef(p.GetOperation(), &b.OperationProcessID, &b.OperationID)
	appendPQRef(p.GetDuty(), &b.DutyProcessID, &b.DutyID)
	b.DutyRevision.Append(nullUInt(p.GetDutyRevision()))
	(&pqVoteColumns{
		metadataStatus:        &b.MetadataStatus,
		slot:                  b.VoteSlot,
		committeeIndex:        b.VoteCommitteeIndex,
		committeeIndexMissing: &b.VoteCommitteeIndexMissing,
		attestationDataRoot:   b.VoteAttestationDataRoot,
		signers:               b.VoteSigners,
		bitLength:             b.VoteAggregationBitsBitLength,
		ssz:                   b.VoteAggregationBitsSsz,
		bitsMissing:           &b.VoteAggregationBitsMissing,
		committeeMembers:      b.VoteCommitteeMembers,
		committeeStateRoot:    b.VoteCommitteeStateRoot,
		committeeMissing:      &b.VoteCommitteeMissing,
		sszBytes:              b.SizesSszBytes,
		compressedBytes:       b.SizesCompressedPayloadBytes,
		proofBytes:            b.SizesProofBytes,
	}).append(p.GetMetadataStatus(), p.GetVote(), p.GetSizes())
	appendPQPoint(p.GetHandoff(), b.HandoffDateTime, b.HandoffMonoNs, &b.HandoffProcessID, &b.HandoffMissing)
	b.RecipientCount.Append(nullUInt(p.GetRecipientCount()))
	b.ResultOutcome.Append(p.GetResult().GetOutcome())
	b.ResultStage.Append(p.GetResult().GetStage())
	appendPQPoint(p.GetResult().GetAt(), b.ResultDateTime, b.ResultMonoNs, &b.ResultProcessID, &b.ResultMissing)
	b.ResultReason.Append(p.GetResult().GetReason())
	appendPQTime(p.GetClosed().GetAt(), &b.ClosedDateTime, &b.ClosedMonoNs, &b.ClosedProcessID)
	b.ClosedCause.Append(p.GetClosed().GetCause())

	message := p.GetMessage()
	b.MessageTransport.Append(nullString(message.GetTransport()))
	b.MessageGossipMessageID.Append(nullString(message.GetGossipMessageId()))
	b.MessageSlot.Append(nullUInt(message.GetSlot()))
	b.MessageAggregatorIndex.Append(nullUInt(message.GetAggregatorIndex()))
	b.MessageWoofHeaderRoot.Append(nullFixed(message.GetWoofHeaderRoot()))
	b.MessageMissing.Append(nullString(message.GetMissing()))
	appendPQNullablePoint(p.GetOriginDispatch(), b.OriginDispatchDateTime, b.OriginDispatchMonoNs, b.OriginDispatchProcessID, b.OriginDispatchMissing)
	admission := p.GetHandoffAdmission()
	b.HandoffAdmissionOutcome.Append(nullString(admission.GetOutcome()))
	b.HandoffAdmissionReason.Append(nullString(admission.GetReason()))
	appendPQNullablePoint(admission.GetAt(), b.HandoffAdmissionDateTime, b.HandoffAdmissionMonoNs, b.HandoffAdmissionProcessID, b.HandoffAdmissionMissing)

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
