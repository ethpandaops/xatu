package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqAggregatePublishedTableName, xatu.Event_PQ_AGGREGATE_PUBLISHED, func() route.ColumnarBatch { return newpqAggregatePublishedBatch() })
}

func (b *pqAggregatePublishedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqAggregatePublished()
	if err := validate(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	appendEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	b.MessageGossipID.Append(nullString(p.GetMessage().GetGossipId()))
	appendRef(p.GetPublication(), &b.PublicationProcessID, &b.PublicationID)
	appendTime(p.GetRequested(), &b.RequestedDateTime, &b.RequestedMonoNs, &b.RequestedProcessID)
	appendPoint(p.GetReturned(), b.ReturnedDateTime, b.ReturnedMonoNs, &b.ReturnedProcessID, &b.ReturnedMissing)
	b.Outcome.Append(p.GetOutcome())
	b.Reason.Append(p.GetReason())
	appendRef(p.GetOperation(), &b.OperationProcessID, &b.OperationID)
	appendRef(p.GetDuty(), &b.DutyProcessID, &b.DutyID)
	b.DutyRevision.Append(nullUInt(p.GetDutyRevision()))
	(&voteColumns{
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
	appendPoint(p.GetHandoff(), b.HandoffDateTime, b.HandoffMonoNs, &b.HandoffProcessID, &b.HandoffMissing)
	b.RecipientCount.Append(nullUInt(p.GetRecipientCount()))

	b.appendMetadata(event)
	b.rows++

	return nil
}
