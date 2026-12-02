package otel

import (
	"crypto/sha256"
	"encoding/hex"
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
)

func init() {
	register(otelClObjectStageTableName, xatu.Event_OTEL_CL_OBJECT_STAGE, func() route.ColumnarBatch { return newotelClObjectStageBatch() })
}
func (b *otelClObjectStageBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	record, err := cl.DecodeEvent(event)
	if err != nil {
		return err
	}

	p, _ := cl.Payload(event)
	data, _ := record["data"].(map[string]any) // DecodeEvent has validated the object shape.

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.CanonicalRecordJson.Append(p.GetCanonicalRecordJson())
	hash := sha256.Sum256([]byte(p.GetCanonicalRecordJson()))
	b.PayloadHash.Append([]byte(hex.EncodeToString(hash[:])))
	b.ObjectKind.Append(clText(clGet(data, "object_kind")))
	b.MessageMissing.Append(clText(clGet(data, "message", "missing")))
	b.Outcome.Append(clText(clGet(data, "outcome")))
	b.Reason.Append(clText(clGet(data, "reason")))
	b.BeaconBlockRoot.Append(nullString(clText(clGet(data, "object", "beacon_block_root"))))
	b.SignedEnvelopeRoot.Append(nullString(clText(clGet(data, "object", "signed_envelope_root"))))
	b.ExecutionBlockHash.Append(nullString(clText(clGet(data, "object", "execution_block_hash"))))
	b.MessageTopic.Append(nullString(clText(clGet(data, "message", "topic"))))
	b.MessageGossipID.Append(nullString(clText(clGet(data, "message", "gossip_id"))))
	b.Slot.Append(clUInt(clGet(data, "object", "slot")))
	b.BuilderIndex.Append(clUInt(clGet(data, "object", "builder_index")))
	b.ProposerIndex.Append(clUInt(clGet(data, "object", "proposer_index")))
	b.StageID.Append(clText(clGet(data, "stage_id", "id")))
	b.Stage.Append(clText(clGet(data, "stage")))
	b.RelatedReceiptID.Append(nullString(clText(clGet(data, "related_receipt", "id"))))
	b.RelatedReceiptMissing.Append(clText(clGet(data, "related_receipt", "missing")))
	b.RelatedAttemptID.Append(nullString(clText(clGet(data, "related_attempt", "id"))))
	b.RelatedAttemptMissing.Append(clText(clGet(data, "related_attempt", "missing")))
	// Validated exact required clocks; event UTC is this same observed point.
	b.ObservedDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	b.ObservedMonoNs.Append(clUInt(clGet(data, "observed", "mono_ns")).Value)
	b.appendMetadata(event)
	b.rows++

	return nil
}
