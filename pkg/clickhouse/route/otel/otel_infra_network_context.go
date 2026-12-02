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
	register(otelInfraNetworkContextTableName, xatu.Event_OTEL_INFRA_NETWORK_CONTEXT, func() route.ColumnarBatch { return newotelInfraNetworkContextBatch() })
}
func (b *otelInfraNetworkContextBatch) FlattenTo(event *xatu.DecoratedEvent) error {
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
	b.Network.Append(traffic.Text(traffic.Obj(d, "network"), "name"))
	b.ContractVersion.Append(traffic.Text(d, "contract_version"))
	b.HostBootID.Append(traffic.Text(traffic.Obj(d, "host"), "boot_id"))
	b.ObservedMonoNs.Append(traffic.Num(traffic.Obj(d, "observed_at"), "mono_ns"))

	ids, generations, nodes := []string{}, []string{}, []string{}

	for _, v := range traffic.List(d, "sources") {
		s := traffic.Map(v)
		ids = append(ids, traffic.Text(s, "id"))
		generations = append(generations, traffic.Text(s, "generation"))
	}

	for _, v := range traffic.List(d, "services") {
		nodes = append(nodes, traffic.Text(traffic.Map(v), "node_id"))
	}

	b.SourceIds.Append(ids)
	b.SourceGenerations.Append(generations)
	b.ServiceNodeIds.Append(nodes)

	b.appendMetadata(event)
	b.rows++

	return nil
}
