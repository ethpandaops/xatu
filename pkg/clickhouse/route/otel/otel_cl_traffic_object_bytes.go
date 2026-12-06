package otel

import (
	"time"

	chproto "github.com/ClickHouse/ch-go/proto"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/cl"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelClTrafficObjectBytesTableName, xatu.Event_OTEL_CL_TRAFFIC_OBJECT_BYTES, func() route.ColumnarBatch {
		return newotelClTrafficObjectBytesBatch()
	})
}

func (b *otelClTrafficObjectBytesBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelClTrafficObjectBytes()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.Protocol.Append(p.GetProtocol())
	b.Direction.Append(p.GetDirection())
	b.WindowStartUnixNs.Append(p.GetWindowStartUnixNs().GetValue())
	b.WindowEndUnixNs.Append(p.GetWindowEndUnixNs().GetValue())
	b.ClockUncertainSinceUnixNs.Append(nullUInt(p.GetClockUncertainSinceUnixNs()))
	b.BatchIndex.Append(nullUInt32(p.GetBatch().GetIndex()))

	seal := p.GetSeal()
	b.SealBatchCount.Append(nullUInt32(seal.GetBatchCount()))
	b.SealStatus.Append(nullString(seal.GetStatus()))
	b.SealUnresolvedBytes.Append(route.NullableInt64(seal.GetUnresolvedBytes()))
	b.SealCaptureLostBytes.Append(route.NullableInt64(seal.GetCaptureLostBytes()))
	b.appendObjectRows(p.GetBatch().GetRows())

	b.RecordDigest.Append(p.GetEnvelope().GetRecordDigest())
	b.appendMetadata(event)
	b.rows++

	return nil
}

func (b *otelClTrafficObjectBytesBatch) appendObjectRows(rows []*cl.TrafficObjectRow) {
	b.RowKind.Append(pluckColumn(rows, (*cl.TrafficObjectRow).GetKind))
	b.RowTopic.Append(pluckColumn(rows, (*cl.TrafficObjectRow).GetTopic))
	b.RowNativeID.Append(pluckColumn(rows, (*cl.TrafficObjectRow).GetNativeId))
	b.RowDataBytes.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[int64] {
		return route.NullableInt64(r.GetBytes().GetDataBytes())
	}))
	b.RowControlBytes.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[int64] {
		return route.NullableInt64(r.GetBytes().GetControlBytes())
	}))
	b.RowFramingBytes.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[int64] {
		return route.NullableInt64(r.GetBytes().GetFramingBytes())
	}))
	b.RowReferenceBytes.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[int64] {
		return route.NullableInt64(r.GetBytes().GetReferenceBytes())
	}))
	b.RowAliasRule.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[string] {
		return nullString(r.GetAlias().GetRule())
	}))
	b.RowAliasCommitment.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[string] {
		return nullString(r.GetAlias().GetCommitment())
	}))
	b.RowAliasSlot.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[uint64] {
		return nullUInt(r.GetAlias().GetSlot())
	}))
	b.RowAliasColumnIndex.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[uint64] {
		return nullUInt(r.GetAlias().GetColumnIndex())
	}))
	b.RowAliasProvenance.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[string] {
		return nullString(r.GetAlias().GetProvenance())
	}))
	b.RowAliasEvidence.Append(pluckColumn(rows, func(r *cl.TrafficObjectRow) chproto.Nullable[string] {
		return nullString(r.GetAlias().GetEvidence())
	}))
}
