package otel

import (
	"crypto/sha256"
	"encoding/hex"
	"time"

	"github.com/ClickHouse/ch-go/proto"
	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/traffic"
)

func init() {
	register(otelClTrafficTableName, xatu.Event_OTEL_CL_TRAFFIC, func() route.ColumnarBatch { return newotelClTrafficBatch() })
}
func (b *otelClTrafficBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	r, err := traffic.DecodeEvent(event)
	if err != nil {
		return err
	}

	p, _ := traffic.Payload(event)
	d := traffic.Obj(r, "data")

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.SourceResourceJson.Append(p.GetSourceResourceJson())
	b.SourceHostID.Append(p.GetHostId())
	b.CanonicalRecordJson.Append(p.GetCanonicalRecordJson())
	hash := sha256.Sum256([]byte(p.GetCanonicalRecordJson() + "\x00" + p.GetSourceResourceJson()))
	b.PayloadHash.Append([]byte(hex.EncodeToString(hash[:])))

	a := traffic.Obj(d, "window_start")
	b.WindowStartUnixNs.Append(traffic.Num(a, "unix_ns"))
	b.WindowStartMonoNs.Append(traffic.Num(a, "mono_ns"))

	ids, indices := []uint64{}, []uint64{}
	directions, missing := []string{}, []string{}
	sizes, units := []proto.Nullable[uint64]{}, []proto.Nullable[uint64]{}

	for _, v := range traffic.List(d, "series") {
		s := traffic.Map(v)
		for i, v := range traffic.List(s, "buckets") {
			bucket := traffic.Map(v)
			for _, dir := range []string{"rx", "tx"} {
				x := traffic.Obj(bucket, dir)

				ids = append(ids, traffic.Num(s, "descriptor_id"))
				indices = append(indices, uint64(i))
				directions = append(directions, dir)
				missing = append(missing, traffic.Text(x, "missing"))
				sizes = append(sizes, trafficNullable(x["payload_bytes"]))
				units = append(units, trafficNullable(x["units"]))
			}
		}
	}

	b.DescriptorIds.Append(ids)
	b.BucketIndices.Append(indices)
	b.Directions.Append(directions)
	b.PayloadBytes.Append(sizes)
	b.Units.Append(units)
	b.MissingReasons.Append(missing)

	b.appendMetadata(event)
	b.rows++

	return nil
}
