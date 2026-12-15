package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelOrbitContextTableName, xatu.Event_OTEL_ORBIT_CONTEXT, func() route.ColumnarBatch {
		return newotelOrbitContextBatch()
	})
}

func (b *otelOrbitContextBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelOrbitContext()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.ChainGenesisValidatorsRoot.Append([]byte(p.GetChain().GetGenesisValidatorsRoot()))
	b.ChainGenesisTimeUnixSeconds.Append(p.GetChain().GetGenesisTimeUnixSeconds().GetValue())
	b.ChainSlotDurationNs.Append(p.GetChain().GetSlotDurationNs().GetValue())
	b.ForkDigest.Append([]byte(p.GetForkDigest()))
	b.ClientRevision.Append(p.GetClientRevision())
	b.InstrumentationRevision.Append(p.GetInstrumentationRevision())
	b.DeploymentRef.Append(p.GetDeploymentRef())
	b.ClockSourceProcessID.Append(p.GetClock().GetSourceProcessId())
	b.ClockWallResolutionNs.Append(p.GetClock().GetWallResolutionNs().GetValue())
	b.ClockMonotonicResolutionNs.Append(p.GetClock().GetMonotonicResolutionNs().GetValue())
	b.ClockMonotonicOrigin.Append(p.GetClock().GetMonotonicOrigin())
	b.DutyHookStatus.Append(p.GetHooks().GetDuty().GetStatus())
	b.DutyHookDescription.Append(p.GetHooks().GetDuty().GetDescription())
	b.PackingHookStatus.Append(p.GetHooks().GetPacking().GetStatus())
	b.PackingHookDescription.Append(p.GetHooks().GetPacking().GetDescription())
	b.VerificationHookStatus.Append(p.GetHooks().GetVerification().GetStatus())
	b.VerificationHookDescription.Append(p.GetHooks().GetVerification().GetDescription())
	b.SignatureLimitsTotal.Append(p.GetSignatureLimits().GetTotal().GetValue())
	b.SignatureLimitsOrbit.Append(p.GetSignatureLimits().GetOrbit().GetValue())
	b.SignatureLimitsAttesterSlashing.Append(p.GetSignatureLimits().GetAttesterSlashing().GetValue())
	b.SignatureLimitsXmssSignatureBytes.Append(p.GetSignatureLimits().GetXmssSignatureBytes().GetValue())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}
