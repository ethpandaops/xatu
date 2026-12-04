package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClTrafficContextTableName, xatu.Event_OTEL_CL_TRAFFIC_CONTEXT, func() route.ColumnarBatch { return newotelClTrafficContextBatch() })
}

func (b *otelClTrafficContextBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClTrafficContext()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.Network.Append(p.GetNetwork())
	b.GenesisValidatorsRoot.Append([]byte(p.GetGenesisValidatorsRoot()))
	b.GenesisDateTime.Append(route.TelemetryTime(p.GetGenesisTimeUnixNs()))
	b.SlotDurationNs.Append(p.GetSlotDurationNs().GetValue())
	b.ClientVersion.Append(p.GetClientVersion())
	b.NetworkLibraryRevision.Append(p.GetNetworkLibraryRevision())
	b.InstrumentationRevision.Append(p.GetInstrumentationRevision())
	b.DeploymentRef.Append(p.GetDeploymentRef())
	b.SubscriptionConfigRef.Append(p.GetSubscriptionConfigRef())

	descriptors := p.GetDescriptors()
	ids := make([]uint8, len(descriptors))
	columns := make([][]string, 10)

	for i, d := range descriptors {
		ids[i] = uint8(d.GetId()) //nolint:gosec // the converter bounds descriptor IDs to 0-15

		for c, v := range []string{
			d.GetCategory(), d.GetProtocol(), d.GetRepresentation(), d.GetEncoding(),
			d.GetRx().GetStatus(), d.GetRx().GetHook(), d.GetRx().GetDispatchBeforeHook(),
			d.GetTx().GetStatus(), d.GetTx().GetHook(), d.GetTx().GetDispatchBeforeHook(),
		} {
			columns[c] = append(columns[c], v)
		}
	}

	b.DescriptorID.Append(ids)

	for c, col := range []*chproto.ColArr[string]{
		b.DescriptorCategory, b.DescriptorProtocol, b.DescriptorRepresentation, b.DescriptorEncoding,
		b.DescriptorRxStatus, b.DescriptorRxHook, b.DescriptorRxDispatchBeforeHook,
		b.DescriptorTxStatus, b.DescriptorTxHook, b.DescriptorTxDispatchBeforeHook,
	} {
		col.Append(append([]string{}, columns[c]...))
	}

	b.appendMetadata(event)
	b.rows++

	return nil
}
