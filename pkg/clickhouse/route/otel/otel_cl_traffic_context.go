package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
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

	b.appendProtocolCoverage(p.GetProtocolIo())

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

func (b *otelClTrafficContextBatch) appendProtocolCoverage(coverage *cl.ProtocolIo) {
	b.ProtocolIoPresent.Append(coverage != nil)
	b.ProtocolGossipsubNegotiatedIds.Append(append([]string{}, coverage.GetGossipsubNegotiatedIds()...))
	b.ProtocolWaggleNegotiatedIds.Append(append([]string{}, coverage.GetWaggleNegotiatedIds()...))
	b.appendProtocolDirections(coverage.GetDirections())
	b.appendProtocolCategories(coverage.GetCategories())
	b.appendProtocolObjectKinds(coverage.GetObjectKinds())
}

func (b *otelClTrafficContextBatch) appendProtocolDirections(directions []*cl.ProtocolIoDirection) {
	b.ProtocolDirectionProtocol.Append(pluckColumn(directions, (*cl.ProtocolIoDirection).GetProtocol))
	b.ProtocolDirectionDirection.Append(pluckColumn(directions, (*cl.ProtocolIoDirection).GetDirection))
	b.ProtocolDirectionTotalStatus.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetTotal().GetStatus())
	}))
	b.ProtocolDirectionTotalHook.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetTotal().GetHook())
	}))
	b.ProtocolDirectionTotalDispatchBeforeHook.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetTotal().GetDispatchBeforeHook())
	}))
	b.ProtocolDirectionPartitionStatus.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetPartition().GetStatus())
	}))
	b.ProtocolDirectionPartitionHook.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetPartition().GetHook())
	}))
	b.ProtocolDirectionPartitionDispatchBeforeHook.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetPartition().GetDispatchBeforeHook())
	}))
	b.ProtocolDirectionIDTopicResolutionMaxEntries.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[uint32] {
		return nullUInt32(d.GetIdTopicResolution().GetMaxEntries())
	}))
	b.ProtocolDirectionIDTopicResolutionMaxAgeNs.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[uint64] {
		return nullUInt(d.GetIdTopicResolution().GetMaxAgeNs())
	}))
	b.ProtocolDirectionIDTopicResolutionEvidence.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetIdTopicResolution().GetEvidence())
	}))
	b.ProtocolDirectionObjectsHookHook.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetObjects().GetHook().GetHook())
	}))
	b.ProtocolDirectionObjectsHookDispatchBeforeHook.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[string] {
		return nullString(d.GetObjects().GetHook().GetDispatchBeforeHook())
	}))
	b.ProtocolDirectionObjectsFollowupNs.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[uint64] {
		return nullUInt(d.GetObjects().GetFollowupNs())
	}))
	b.ProtocolDirectionObjectsMaxWindowNs.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[uint64] {
		return nullUInt(d.GetObjects().GetMaxWindowNs())
	}))
	b.ProtocolDirectionObjectsMaxRowsPerWindow.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[uint32] {
		return nullUInt32(d.GetObjects().GetMaxRowsPerWindow())
	}))
	b.ProtocolDirectionObjectsMaxPendingWindows.Append(pluckColumn(directions, func(d *cl.ProtocolIoDirection) chproto.Nullable[uint32] {
		return nullUInt32(d.GetObjects().GetMaxPendingWindows())
	}))
}

func (b *otelClTrafficContextBatch) appendProtocolCategories(categories []*cl.ProtocolIoCategory) {
	b.ProtocolCategoryProtocol.Append(pluckColumn(categories, (*cl.ProtocolIoCategory).GetProtocol))
	b.ProtocolCategoryDirection.Append(pluckColumn(categories, (*cl.ProtocolIoCategory).GetDirection))
	b.ProtocolCategoryCategory.Append(pluckColumn(categories, (*cl.ProtocolIoCategory).GetCategory))
	b.ProtocolCategoryStatus.Append(pluckColumn(categories, (*cl.ProtocolIoCategory).GetStatus))
}

func (b *otelClTrafficContextBatch) appendProtocolObjectKinds(kinds []*cl.ProtocolIoObjectKind) {
	b.ProtocolObjectProtocol.Append(pluckColumn(kinds, (*cl.ProtocolIoObjectKind).GetProtocol))
	b.ProtocolObjectDirection.Append(pluckColumn(kinds, (*cl.ProtocolIoObjectKind).GetDirection))
	b.ProtocolObjectKind.Append(pluckColumn(kinds, (*cl.ProtocolIoObjectKind).GetKind))
	b.ProtocolObjectOwnedFrames.Append(pluckColumn(kinds, func(k *cl.ProtocolIoObjectKind) chproto.Nullable[string] {
		return nullString(k.GetOwnedFrames())
	}))
	b.ProtocolObjectReferenceControl.Append(pluckColumn(kinds, func(k *cl.ProtocolIoObjectKind) chproto.Nullable[string] {
		return nullString(k.GetReferenceControl())
	}))
	b.ProtocolObjectIDRule.Append(pluckColumn(kinds, func(k *cl.ProtocolIoObjectKind) chproto.Nullable[string] {
		return nullString(k.GetIdRule())
	}))
	b.ProtocolObjectIDScope.Append(pluckColumn(kinds, func(k *cl.ProtocolIoObjectKind) chproto.Nullable[string] {
		return nullString(k.GetIdScope())
	}))
}
