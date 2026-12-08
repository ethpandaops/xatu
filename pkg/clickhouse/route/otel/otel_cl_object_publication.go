package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClObjectPublicationTableName, xatu.Event_OTEL_CL_OBJECT_PUBLICATION, func() route.ColumnarBatch { return newotelClObjectPublicationBatch() })
}

func (b *otelClObjectPublicationBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClObjectPublication()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.PublicationID.Append(p.GetPublicationId())
	b.ObjectKind.Append(p.GetObjectKind())
	(&clObjectColumns{&b.ObjectMissing, b.ObjectSlot, b.ObjectBeaconBlockRoot, b.ObjectProposerIndex, b.ObjectBuilderIndex, b.ObjectExecutionBlockHash, b.ObjectSignedEnvelopeRoot}).append(p.GetObject())
	(&clVoteColumns{
		forkDigest:        b.ObjectForkDigest,
		signedVoteRoot:    b.ObjectSignedVoteRoot,
		validatorIndex:    b.ObjectValidatorIndex,
		payloadPresent:    b.ObjectPayloadPresent,
		blobDataAvailable: b.ObjectBlobDataAvailable,
		committeeIndex:    b.ObjectCommitteeIndex,
		attesterIndex:     b.ObjectAttesterIndex,
	}).append(p.GetObject())
	b.AttestationSubnet.Append(nullUInt32(p.GetAttestationSubnet()))
	appendCLMessage(p.GetMessage(), &b.MessageTopic, &b.MessageGossipID, &b.MessageMissing)
	b.Role.Append(p.GetRole())
	b.OriginBasis.Append(p.GetOriginBasis())
	b.OriginReference.Append(p.GetOriginReference())
	appendCLPoint(p.GetHandoff(), b.HandoffDateTime, b.HandoffMonoNs, &b.HandoffMissing)
	appendCLPoint(p.GetInvoked(), b.InvokedDateTime, b.InvokedMonoNs, &b.InvokedMissing)
	b.ResultOutcome.Append(p.GetResult().GetOutcome())
	b.ResultStage.Append(p.GetResult().GetStage())
	appendCLPoint(p.GetResult().GetAt(), b.ResultDateTime, b.ResultMonoNs, &b.ResultMissing)
	b.ResultReason.Append(p.GetResult().GetReason())
	appendCLTime(p.GetClosed().GetAt(), &b.ClosedDateTime, &b.ClosedMonoNs)
	b.ClosedCause.Append(p.GetClosed().GetCause())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
