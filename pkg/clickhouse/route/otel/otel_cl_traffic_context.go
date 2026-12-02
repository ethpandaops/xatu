package otel

import (
	"crypto/sha256"
	"encoding/hex"
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/traffic"
)

func init() {
	register(otelClTrafficContextTableName, xatu.Event_OTEL_CL_TRAFFIC_CONTEXT, func() route.ColumnarBatch { return newotelClTrafficContextBatch() })
}
func (b *otelClTrafficContextBatch) FlattenTo(event *xatu.DecoratedEvent) error {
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
	b.Network.Append(traffic.Text(d, "network"))
	b.GenesisValidatorsRoot.Append(traffic.Text(d, "genesis_validators_root"))
	b.EffectiveFromMonoNs.Append(traffic.Num(d, "effective_from_mono_ns"))
	b.WindowOriginMonoNs.Append(traffic.Num(d, "window_origin_mono_ns"))
	a := traffic.Obj(d, "clock_anchor")
	b.AnchorUnixNs.Append(traffic.Num(a, "unix_ns"))
	b.AnchorMonoNs.Append(traffic.Num(a, "mono_ns"))
	b.LegacyMode.Append(traffic.Text(traffic.Obj(d, "legacy_aggregate"), "mode"))

	categories, representations := []string{}, []string{}

	for _, v := range traffic.List(d, "descriptors") {
		x := traffic.Map(v)
		categories = append(categories, traffic.Text(x, "category"))
		representations = append(representations, traffic.Text(x, "representation"))
	}

	b.DescriptorCategories.Append(categories)
	b.DescriptorRepresentations.Append(representations)

	b.appendMetadata(event)
	b.rows++

	return nil
}
