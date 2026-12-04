package otel

import (
	"time"

	"github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelPqContextTableName, xatu.Event_OTEL_PQ_CONTEXT, func() route.ColumnarBatch { return newotelPqContextBatch() })
}

func (b *otelPqContextBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelPqContext()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.Network.Append(p.GetNetwork())
	b.GenesisRoot.Append([]byte(p.GetGenesisRoot()))
	b.GenesisDateTime.Append(route.TelemetryTime(p.GetGenesisUnixNs()))
	b.SlotNs.Append(p.GetSlotNs().GetValue())
	b.ClientCommit.Append(p.GetClientCommit())
	b.ProverRevision.Append(p.GetProverRevision())

	if params := p.GetProofParameters(); params != nil {
		b.ProofParameters.Append(proto.NewNullable(params.GetValue()))
	} else {
		b.ProofParameters.Append(proto.Nullable[string]{})
	}

	b.HardwareRef.Append(p.GetHardwareRef())
	b.MetricsNodeRef.Append(p.GetMetricsNodeRef())
	b.EffectiveProverThreads.Append(nullUInt(p.GetEffectiveProverThreads()))
	b.ScheduleRef.Append(p.GetScheduleRef())
	b.GossipIDAlgorithm.Append(p.GetGossipIdAlgorithm())
	b.InstrumentationRevision.Append(p.GetInstrumentationRevision())

	hooks := p.GetHooks()
	b.HooksReceiptCodeLocation.Append(hooks.GetReceipt().GetCodeLocation())
	b.HooksReceiptDecompression.Append(hooks.GetReceipt().GetDecompression())
	b.HooksReceiptDeduplication.Append(hooks.GetReceipt().GetDeduplication())
	b.HooksValidationStart.Append(hooks.GetValidationStart())
	b.HooksValidationFinish.Append(hooks.GetValidationFinish())
	b.HooksUsable.Append(hooks.GetUsable())
	b.HooksPublish.Append(hooks.GetPublish())
	b.HooksBackendStart.Append(hooks.GetBackendStart())
	b.HooksBackendFinish.Append(hooks.GetBackendFinish())
	b.HooksBackendScope.Append(hooks.GetBackendScope())
	b.HooksCallerScope.Append(hooks.GetCallerScope())
	b.HooksProofVerifyScope.Append(hooks.GetProofVerifyScope())
	b.HooksValidationBatching.Append(hooks.GetValidationBatching())
	b.HooksValidationBatch.Append(hooks.GetValidationBatch())
	b.Unavailable.Append(append([]string{}, p.GetUnavailable()...))

	b.appendMetadata(event)
	b.rows++

	return nil
}
