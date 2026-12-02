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
	register(otelInfraNetworkSamplesTableName, xatu.Event_OTEL_INFRA_NETWORK_SAMPLES, func() route.ColumnarBatch { return newotelInfraNetworkSamplesBatch() })
}
func (b *otelInfraNetworkSamplesBatch) FlattenTo(event *xatu.DecoratedEvent) error {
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
	b.ContractVersion.Append(traffic.Text(d, "contract_version"))
	b.WindowSeq.Append(traffic.Num(d, "window_seq"))
	b.FragmentIndex.Append(traffic.Num(d, "fragment_index"))
	b.FragmentCount.Append(traffic.Num(d, "fragment_count"))
	a, z := traffic.Obj(d, "start_anchor"), traffic.Obj(d, "anchor")
	b.StartAnchorUnixNs.Append(traffic.Num(a, "unix_ns"))
	b.StartAnchorMonoNs.Append(traffic.Num(a, "mono_ns"))
	b.AnchorUnixNs.Append(traffic.Num(z, "unix_ns"))
	b.AnchorMonoNs.Append(traffic.Num(z, "mono_ns"))
	b.ClockContinuity.Append(traffic.Text(d, "clock_continuity"))

	ids, statuses, missing := []string{}, []string{}, []string{}
	polls, starts, ends, readIndices, metricIndices := []uint64{}, []uint64{}, []uint64{}, []uint64{}, []uint64{}
	values := []proto.Nullable[uint64]{}

	for i, v := range traffic.List(d, "observations") {
		o := traffic.Map(v)
		ids = append(ids, traffic.Text(o, "source_id"))
		statuses = append(statuses, traffic.Text(o, "status"))
		polls = append(polls, traffic.Num(o, "poll_seq"))
		starts = append(starts, traffic.Num(o, "read_start_mono_ns"))

		ends = append(ends, traffic.Num(o, "read_end_mono_ns"))
		for j, v := range traffic.List(o, "values") {
			readIndices = append(readIndices, uint64(i))
			metricIndices = append(metricIndices, uint64(j))
			values = append(values, trafficNullable(v))
			missing = append(missing, traffic.Text(traffic.Map(v), "missing"))
		}
	}

	b.ReadSourceIds.Append(ids)
	b.ReadPollSeqs.Append(polls)
	b.ReadStartMonoNs.Append(starts)
	b.ReadEndMonoNs.Append(ends)
	b.ReadStatuses.Append(statuses)
	b.ValueReadIndices.Append(readIndices)
	b.ValueMetricIndices.Append(metricIndices)
	b.MetricValues.Append(values)
	b.MissingReasons.Append(missing)

	b.appendMetadata(event)
	b.rows++

	return nil
}
