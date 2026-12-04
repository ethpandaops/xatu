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

	stream := p.GetStreamIo()
	b.StreamIoRxStatus.Append(trafficText(stream.GetRx().GetStatus()))
	b.StreamIoRxHook.Append(trafficText(stream.GetRx().GetHook()))
	b.StreamIoRxDispatchBeforeHook.Append(trafficText(stream.GetRx().GetDispatchBeforeHook()))
	b.StreamIoTxStatus.Append(trafficText(stream.GetTx().GetStatus()))
	b.StreamIoTxHook.Append(trafficText(stream.GetTx().GetHook()))
	b.StreamIoTxDispatchBeforeHook.Append(trafficText(stream.GetTx().GetDispatchBeforeHook()))

	rpc := p.GetRpcIo()
	b.RPCIoRxHook.Append(trafficText(rpc.GetRx().GetHook()))
	b.RPCIoRxDispatchBeforeHook.Append(trafficText(rpc.GetRx().GetDispatchBeforeHook()))
	b.RPCIoTxHook.Append(trafficText(rpc.GetTx().GetHook()))
	b.RPCIoTxDispatchBeforeHook.Append(trafficText(rpc.GetTx().GetDispatchBeforeHook()))

	methods := rpc.GetMethods()
	names := make([]string, 0, len(methods))
	rxStatuses := make([]string, 0, len(methods))
	txStatuses := make([]string, 0, len(methods))

	for _, method := range methods {
		names = append(names, method.GetMethod())
		rxStatuses = append(rxStatuses, method.GetRx())
		txStatuses = append(txStatuses, method.GetTx())
	}

	b.RPCIoMethod.Append(names)
	b.RPCIoRxStatus.Append(rxStatuses)
	b.RPCIoTxStatus.Append(txStatuses)

	waggle := p.GetWaggleIo()
	b.WaggleIoCategory.Append(trafficText(waggle.GetCategory()))
	b.WaggleIoProtocol.Append(trafficText(waggle.GetProtocol()))
	b.WaggleIoNetworkLibraryRevision.Append(trafficText(waggle.GetNetworkLibraryRevision()))
	b.WaggleIoRxStatus.Append(trafficText(waggle.GetRx().GetStatus()))
	b.WaggleIoRxHook.Append(trafficText(waggle.GetRx().GetHook()))
	b.WaggleIoRxDispatchBeforeHook.Append(trafficText(waggle.GetRx().GetDispatchBeforeHook()))
	b.WaggleIoTxStatus.Append(trafficText(waggle.GetTx().GetStatus()))
	b.WaggleIoTxHook.Append(trafficText(waggle.GetTx().GetHook()))
	b.WaggleIoTxDispatchBeforeHook.Append(trafficText(waggle.GetTx().GetDispatchBeforeHook()))

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}

func trafficText(value string) chproto.Nullable[string] {
	if value == "" {
		return chproto.Nullable[string]{}
	}

	return chproto.NewNullable(value)
}
