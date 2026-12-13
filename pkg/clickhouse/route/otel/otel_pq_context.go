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

	gossipsub := p.GetAggregateTransports().GetGossipsub()
	b.AggregateTransportsGossipsubIdentityRule.Append(nullString(gossipsub.GetIdentityRule()))
	b.AggregateTransportsGossipsubReceiptCodeLocation.Append(nullString(gossipsub.GetReceipt().GetCodeLocation()))
	b.AggregateTransportsGossipsubReceiptDecompression.Append(nullString(gossipsub.GetReceipt().GetDecompression()))
	b.AggregateTransportsGossipsubReceiptDeduplication.Append(nullString(gossipsub.GetReceipt().GetDeduplication()))
	b.AggregateTransportsGossipsubIncompleteReceiveCoverage.Append(nullString(gossipsub.GetIncompleteReceive().GetCoverage()))
	b.AggregateTransportsGossipsubIncompleteReceiveCodeLocation.Append(nullString(gossipsub.GetIncompleteReceive().GetCodeLocation()))
	b.AggregateTransportsGossipsubPublishCodeLocation.Append(nullString(gossipsub.GetPublish().GetCodeLocation()))
	b.AggregateTransportsGossipsubPublishAcceptance.Append(nullString(gossipsub.GetPublish().GetAcceptance()))
	b.AggregateTransportsGossipsubPublishOriginDispatch.Append(nullString(gossipsub.GetPublish().GetOriginDispatch()))

	waggle := p.GetAggregateTransports().GetWaggle()
	b.AggregateTransportsWaggleIdentityRule.Append(nullString(waggle.GetIdentityRule()))
	b.AggregateTransportsWaggleReceiptCodeLocation.Append(nullString(waggle.GetReceipt().GetCodeLocation()))
	b.AggregateTransportsWaggleReceiptDecompression.Append(nullString(waggle.GetReceipt().GetDecompression()))
	b.AggregateTransportsWaggleReceiptDeduplication.Append(nullString(waggle.GetReceipt().GetDeduplication()))
	b.AggregateTransportsWaggleIncompleteReceiveCoverage.Append(nullString(waggle.GetIncompleteReceive().GetCoverage()))
	b.AggregateTransportsWaggleIncompleteReceiveCodeLocation.Append(nullString(waggle.GetIncompleteReceive().GetCodeLocation()))
	b.AggregateTransportsWagglePublishCodeLocation.Append(nullString(waggle.GetPublish().GetCodeLocation()))
	b.AggregateTransportsWagglePublishAcceptance.Append(nullString(waggle.GetPublish().GetAcceptance()))
	b.AggregateTransportsWagglePublishOriginDispatch.Append(nullString(waggle.GetPublish().GetOriginDispatch()))
	b.AggregateTransportsWaggleReconstructionCoverage.Append(nullString(waggle.GetReconstruction().GetCoverage()))
	b.AggregateTransportsWaggleReconstructionCodeLocation.Append(nullString(waggle.GetReconstruction().GetCodeLocation()))
	b.AggregateTransportsWaggleReconstructionCondition.Append(nullString(waggle.GetReconstruction().GetCondition()))
	b.AggregateTransportsWagglePieceProgressCoverage.Append(nullString(waggle.GetPieceProgress().GetCoverage()))
	b.AggregateTransportsWagglePieceProgressCodeLocation.Append(nullString(waggle.GetPieceProgress().GetCodeLocation()))
	b.AggregateTransportsWagglePieceProgressSamplingPolicy.Append(nullString(waggle.GetPieceProgress().GetSamplingPolicy()))
	b.AggregateTransportsWagglePieceProgressFormat.Append(nullString(waggle.GetPieceProgress().GetFormat()))
	b.AggregateTransportsWaggleDisseminationPolicyPushPhaseMsMissing.Append(nullString(waggle.GetDisseminationPolicy().GetPushPhaseMsMissing()))
	b.AggregateTransportsWaggleDisseminationPolicyRequestDelayMsMissing.Append(nullString(waggle.GetDisseminationPolicy().GetRequestDelayMsMissing()))
	b.AggregateTransportsWaggleDisseminationPolicyPushPhaseMs.Append(nullUInt32(waggle.GetDisseminationPolicy().GetPushPhaseMs()))
	b.AggregateTransportsWaggleDisseminationPolicyRequestDelayMs.Append(nullUInt32(waggle.GetDisseminationPolicy().GetRequestDelayMs()))

	wap := p.GetWap()
	b.WapRequestsCoverage.Append(nullString(wap.GetRequests().GetCoverage()))
	b.WapRequestsDescription.Append(nullString(wap.GetRequests().GetDescription()))
	b.WapRequestWritesCoverage.Append(nullString(wap.GetRequestWrites().GetCoverage()))
	b.WapRequestWritesDescription.Append(nullString(wap.GetRequestWrites().GetDescription()))
	b.WapSuppressionReadyCoverage.Append(nullString(wap.GetSuppressionReady().GetCoverage()))
	b.WapSuppressionReadyDescription.Append(nullString(wap.GetSuppressionReady().GetDescription()))
	b.WapSuppressionCoverage.Append(nullString(wap.GetSuppression().GetCoverage()))
	b.WapSuppressionDescription.Append(nullString(wap.GetSuppression().GetDescription()))
	b.WapServiceCoverage.Append(nullString(wap.GetService().GetCoverage()))
	b.WapServiceDescription.Append(nullString(wap.GetService().GetDescription()))

	acceleration := wap.GetAcceleration()
	b.WapAccelerationCoverage.Append(nullString(acceleration.GetCoverage()))
	b.WapAccelerationDescription.Append(nullString(acceleration.GetDescription()))
	b.WapAccelerationStrategies.Append(acceleration.GetStrategies())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
