package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqAggregatePublishedTableName, xatu.Event_OTEL_PQ_AGGREGATE_PUBLISHED, func() route.ColumnarBatch { return newotelPqAggregatePublishedBatch() })
}

func (b *otelPqAggregatePublishedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqAggregatePublished()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	b.MessageGossipID.Append(nullString(p.GetMessage().GetGossipId()))
	appendPQRef(p.GetPublication(), &b.PublicationProcessID, &b.PublicationID)
	appendPQTime(p.GetRequested(), &b.RequestedDateTime, &b.RequestedMonoNs, &b.RequestedProcessID)
	appendPQPoint(p.GetReturned(), b.ReturnedDateTime, b.ReturnedMonoNs, &b.ReturnedProcessID, &b.ReturnedMissing)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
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

	b.appendMetadata(event)
	b.rows++

	return nil
}
