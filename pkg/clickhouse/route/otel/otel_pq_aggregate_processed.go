package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqAggregateProcessedTableName, xatu.Event_OTEL_PQ_AGGREGATE_PROCESSED, func() route.ColumnarBatch { return newotelPqAggregateProcessedBatch() })
}

func (b *otelPqAggregateProcessedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqAggregateProcessed()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.MessageTopic.Append(p.GetMessage().GetTopic())
	b.MessageGossipID.Append(p.GetMessage().GetGossipId())
	appendPQRef(p.GetAttempt(), &b.AttemptProcessID, &b.AttemptID)
	appendPQRef(p.GetReceiptAttempt(), &b.ReceiptAttemptProcessID, &b.ReceiptAttemptID)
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
	appendPQPoint(p.GetQueued(), b.QueuedDateTime, b.QueuedMonoNs, &b.QueuedProcessID, &b.QueuedMissing)
	appendPQPoint(p.GetStarted(), b.StartedDateTime, b.StartedMonoNs, &b.StartedProcessID, &b.StartedMissing)
	appendPQPoint(p.GetFinished(), b.FinishedDateTime, b.FinishedMonoNs, &b.FinishedProcessID, &b.FinishedMissing)
	appendPQPoint(p.GetUsable(), b.UsableDateTime, b.UsableMonoNs, &b.UsableProcessID, &b.UsableMissing)
	b.ValidationOutcome.Append(p.GetValidationOutcome())
	b.PoolOutcome.Append(p.GetPoolOutcome())
	b.Reason.Append(p.GetReason())
	appendPQRef(p.GetBatch(), &b.BatchProcessID, &b.BatchID)
	b.ProofVerifyNs.Append(nullUInt(p.GetProofVerifyNs()))
	b.TerminalStage.Append(p.GetTerminalStage())
	b.ProofVerifyScope.Append(p.GetProofVerifyScope())
	b.ReceiptAttemptMissing.Append(nullString(p.GetReceiptAttemptMissing()))
	appendPQNullablePoint(p.GetSubmitted(), b.SubmittedDateTime, b.SubmittedMonoNs, b.SubmittedProcessID, b.SubmittedMissing)
	b.AdmissionOutcome.Append(nullString(p.GetAdmission().GetOutcome()))
	appendPQNullablePoint(p.GetAdmission().GetAt(), b.AdmissionDateTime, b.AdmissionMonoNs, b.AdmissionProcessID, b.AdmissionMissing)
	b.AdmissionReason.Append(nullString(p.GetAdmission().GetReason()))
	b.Outcome.Append(nullString(p.GetOutcome()))
	b.DecisionStage.Append(nullString(p.GetDecisionStage()))
	b.PoolReason.Append(nullString(p.GetPoolReason()))
	b.ClosedDateTime.Append(nullDateTime(p.GetClosed().GetAt().GetUnixNs()))
	b.ClosedMonoNs.Append(nullUInt(p.GetClosed().GetAt().GetMonoNs()))
	b.ClosedProcessID.Append(nullString(p.GetClosed().GetAt().GetProcessId()))
	b.ClosedCause.Append(nullString(p.GetClosed().GetCause()))

	message := p.GetMessage()
	b.MessageTransport.Append(nullString(message.GetTransport()))
	b.MessageGossipMessageID.Append(nullString(message.GetGossipMessageId()))
	b.MessageSlot.Append(nullUInt(message.GetSlot()))
	b.MessageAggregatorIndex.Append(nullUInt(message.GetAggregatorIndex()))
	b.MessageWoofHeaderRoot.Append(nullFixed(message.GetWoofHeaderRoot()))

	appendPQNullablePoint(p.GetWapSuppressionReady(), b.WapSuppressionReadyDateTime, b.WapSuppressionReadyMonoNs, b.WapSuppressionReadyProcessID, b.WapSuppressionReadyMissing)

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
