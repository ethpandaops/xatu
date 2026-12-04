package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClContextTableName, xatu.Event_OTEL_CL_CONTEXT, func() route.ColumnarBatch { return newotelClContextBatch() })
}

func (b *otelClContextBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClContext()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.GenesisValidatorsRoot.Append([]byte(p.GetGenesisValidatorsRoot()))
	b.GenesisDateTime.Append(time.Unix(int64(p.GetGenesisTimeUnixSeconds().GetValue()), 0).UTC()) //nolint:gosec // the converter bounds it to the DateTime range
	b.SlotDurationNs.Append(p.GetSlotDurationNs().GetValue())
	b.ClientRevision.Append(p.GetClientRevision())
	b.InstrumentationRevision.Append(p.GetInstrumentationRevision())
	b.Protocol.Append(p.GetProtocol())
	b.ProtocolVariant.Append(p.GetProtocolVariant())
	b.GossipIDRule.Append(p.GetGossipIdRule())
	b.DeploymentRef.Append(p.GetDeploymentRef())
	b.WallResolutionNs.Append(p.GetWallResolutionNs().GetValue())
	b.MonotonicResolutionNs.Append(p.GetMonotonicResolutionNs().GetValue())
	b.MonotonicOrigin.Append(p.GetMonotonicOrigin())

	var block, envelope *cl.Coverage

	for _, c := range p.GetCoverage() {
		switch c.GetObjectKind() {
		case "beacon_block":
			block = c
		case "execution_payload_envelope":
			envelope = c
		}
	}

	(&clCoverageColumns{
		hooks: [8][2]*chproto.ColStr{
			{&b.BlockHandoffStatus, &b.BlockHandoffDescription},
			{&b.BlockNetworkResultStatus, &b.BlockNetworkResultDescription},
			{&b.BlockReceiptStatus, &b.BlockReceiptDescription},
			{&b.BlockDecodeStatus, &b.BlockDecodeDescription},
			{&b.BlockValidationStatus, &b.BlockValidationDescription},
			{&b.BlockImportStatus, &b.BlockImportDescription},
			{&b.BlockPayloadAvailableStatus, &b.BlockPayloadAvailableDescription},
			{&b.BlockExecutionValidationStatus, &b.BlockExecutionValidationDescription},
		},
		afterDecompression:   &b.BlockReceiptAfterDecompression,
		afterDeduplication:   &b.BlockReceiptAfterDeduplication,
		afterValidationQueue: &b.BlockReceiptAfterValidationQueue,
		receiveSources:       b.BlockReceiveSources,
		publicationRoles:     b.BlockPublicationRoles,
	}).append(block)

	(&clCoverageColumns{
		hooks: [8][2]*chproto.ColStr{
			{&b.EnvelopeHandoffStatus, &b.EnvelopeHandoffDescription},
			{&b.EnvelopeNetworkResultStatus, &b.EnvelopeNetworkResultDescription},
			{&b.EnvelopeReceiptStatus, &b.EnvelopeReceiptDescription},
			{&b.EnvelopeDecodeStatus, &b.EnvelopeDecodeDescription},
			{&b.EnvelopeValidationStatus, &b.EnvelopeValidationDescription},
			{&b.EnvelopeImportStatus, &b.EnvelopeImportDescription},
			{&b.EnvelopePayloadAvailableStatus, &b.EnvelopePayloadAvailableDescription},
			{&b.EnvelopeExecutionValidationStatus, &b.EnvelopeExecutionValidationDescription},
		},
		afterDecompression:   &b.EnvelopeReceiptAfterDecompression,
		afterDeduplication:   &b.EnvelopeReceiptAfterDeduplication,
		afterValidationQueue: &b.EnvelopeReceiptAfterValidationQueue,
		receiveSources:       b.EnvelopeReceiveSources,
		publicationRoles:     b.EnvelopePublicationRoles,
	}).append(envelope)

	b.DedupSlots.Append(p.GetDedupSlots().GetValue())
	b.MaxTrackedReceipts.Append(p.GetMaxTrackedReceipts().GetValue())
	b.SummaryTimeoutSlots.Append(p.GetSummaryTimeoutSlots().GetValue())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
