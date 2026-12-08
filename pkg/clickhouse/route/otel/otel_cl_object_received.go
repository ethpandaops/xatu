package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClObjectReceivedTableName, xatu.Event_OTEL_CL_OBJECT_RECEIVED, func() route.ColumnarBatch { return newotelClObjectReceivedBatch() })
}

func (b *otelClObjectReceivedBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClObjectReceived()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.ReceiptID.Append(p.GetReceiptId())
	b.ObjectKind.Append(p.GetObjectKind())
	b.ObjectSlot.Append(nullUInt(p.GetObject().GetSlot()))
	b.ObjectBeaconBlockRoot.Append(nullFixed(p.GetObject().GetBeaconBlockRoot()))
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
	b.Source.Append(p.GetSource())
	appendCLTime(p.GetReceived(), &b.ReceivedDateTime, &b.ReceivedMonoNs)

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
