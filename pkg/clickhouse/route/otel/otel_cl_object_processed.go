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
	register(otelClObjectProcessedTableName, xatu.Event_OTEL_CL_OBJECT_PROCESSED, func() route.ColumnarBatch { return newotelClObjectProcessedBatch() })
}
func (b *otelClObjectProcessedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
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
	b.Source.Append(clText(clGet(data, "source")))
	b.Role.Append(clText(clGet(data, "role")))
	b.OriginBasis.Append(clText(clGet(data, "origin", "basis")))
	b.Outcome.Append(clText(clGet(data, "outcome")))
	b.Reason.Append(clText(clGet(data, "reason")))
	b.ExecutionStatus.Append(clText(clGet(data, "readiness", "execution_status")))
	b.Protocol.Append(clText(clGet(data, "protocol")))
	b.ProtocolVariant.Append(clText(clGet(data, "protocol_variant")))
	b.GossipIDRule.Append(clText(clGet(data, "gossip_id_rule")))
	b.DeploymentRef.Append(clText(clGet(data, "deployment_ref")))
	b.BeaconBlockRoot.Append(nullString(clText(clGet(data, "object", "beacon_block_root"))))
	b.SignedEnvelopeRoot.Append(nullString(clText(clGet(data, "object", "signed_envelope_root"))))
	b.ExecutionBlockHash.Append(nullString(clText(clGet(data, "object", "execution_block_hash"))))
	b.MessageTopic.Append(nullString(clText(clGet(data, "message", "topic"))))
	b.MessageGossipID.Append(nullString(clText(clGet(data, "message", "gossip_id"))))
	b.ReceiptID.Append(nullString(clText(clGet(data, "receipt", "id"))))
	b.AttemptID.Append(nullString(clText(clGet(data, "attempt", "id"))))
	b.PublicationID.Append(nullString(clText(clGet(data, "publication", "id"))))
	b.GenesisValidatorsRoot.Append(nullString(clText(clGet(data, "chain", "genesis_validators_root"))))
	b.Slot.Append(clUInt(clGet(data, "object", "slot")))
	b.BuilderIndex.Append(clUInt(clGet(data, "object", "builder_index")))
	b.ProposerIndex.Append(clUInt(clGet(data, "object", "proposer_index")))
	b.GenesisTimeUnixSeconds.Append(clUInt(clGet(data, "chain", "genesis_time_unix_seconds")))
	b.SlotDurationNs.Append(clUInt(clGet(data, "chain", "slot_duration_ns")))
	appendCLPoint(clGet(data, "handoff"), b.HandoffDateTime, b.HandoffMonoNs, &b.HandoffMissing)
	appendCLPoint(clGet(data, "invoked"), b.InvokedDateTime, b.InvokedMonoNs, &b.InvokedMissing)
	appendCLPoint(clGet(data, "returned"), b.ReturnedDateTime, b.ReturnedMonoNs, &b.ReturnedMissing)
	appendCLPoint(clGet(data, "received"), b.ReceivedDateTime, b.ReceivedMonoNs, &b.ReceivedMissing)
	appendCLPoint(clGet(data, "admitted"), b.AdmittedDateTime, b.AdmittedMonoNs, &b.AdmittedMissing)
	appendCLPoint(clGet(data, "decode_started"), b.DecodeStartedDateTime, b.DecodeStartedMonoNs, &b.DecodeStartedMissing)
	appendCLPoint(clGet(data, "decode_finished"), b.DecodeFinishedDateTime, b.DecodeFinishedMonoNs, &b.DecodeFinishedMissing)
	appendCLPoint(clGet(data, "validation_started"), b.ValidationStartedDateTime, b.ValidationStartedMonoNs, &b.ValidationStartedMissing)
	appendCLPoint(clGet(data, "validation_finished"), b.ValidationFinishedDateTime, b.ValidationFinishedMonoNs, &b.ValidationFinishedMissing)
	appendCLPoint(clGet(data, "terminal"), b.TerminalDateTime, b.TerminalMonoNs, &b.TerminalMissing)
	appendCLPoint(clGet(data, "readiness", "imported"), b.ImportedDateTime, b.ImportedMonoNs, &b.ImportedMissing)
	appendCLPoint(clGet(data, "readiness", "payload_available"), b.PayloadAvailableDateTime, b.PayloadAvailableMonoNs, &b.PayloadAvailableMissing)
	appendCLPoint(clGet(data, "readiness", "execution_validated"), b.ExecutionValidatedDateTime, b.ExecutionValidatedMonoNs, &b.ExecutionValidatedMissing)
	b.appendMetadata(event)
	b.rows++

	return nil
}
