package pq

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(pqAggregateProcessedTableName, xatu.Event_PQ_AGGREGATE_PROCESSED, func() route.ColumnarBatch { return newpqAggregateProcessedBatch() })
}

func (b *pqAggregateProcessedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetPqAggregateProcessed()
	if err := validate(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	appendEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	b.MessageGossipID.Append(p.GetMessage().GetGossipId())
	appendRef(p.GetAttempt(), &b.AttemptProcessID, &b.AttemptID)
	appendRef(p.GetReceiptAttempt(), &b.ReceiptAttemptProcessID, &b.ReceiptAttemptID)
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
	appendPoint(p.GetQueued(), b.QueuedDateTime, b.QueuedMonoNs, &b.QueuedProcessID, &b.QueuedMissing)
	appendPoint(p.GetStarted(), b.StartedDateTime, b.StartedMonoNs, &b.StartedProcessID, &b.StartedMissing)
	appendPoint(p.GetFinished(), b.FinishedDateTime, b.FinishedMonoNs, &b.FinishedProcessID, &b.FinishedMissing)
	appendPoint(p.GetUsable(), b.UsableDateTime, b.UsableMonoNs, &b.UsableProcessID, &b.UsableMissing)
	b.ValidationOutcome.Append(p.GetValidationOutcome())
	b.PoolOutcome.Append(p.GetPoolOutcome())
	b.Reason.Append(p.GetReason())
	appendRef(p.GetBatch(), &b.BatchProcessID, &b.BatchID)
	b.ProofVerifyNs.Append(nullUInt(p.GetProofVerifyNs()))
	b.TerminalStage.Append(p.GetTerminalStage())
	b.ProofVerifyScope.Append(p.GetProofVerifyScope())

	b.appendMetadata(event)
	b.rows++

	return nil
}
