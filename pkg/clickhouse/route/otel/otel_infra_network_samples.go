package otel

import (
	"time"

	"github.com/ethpandaops/xatu/pkg/clickhouse/route"
	"github.com/ethpandaops/xatu/pkg/proto/telemetry/infra"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func init() {
	register(otelInfraNetworkSamplesTableName, xatu.Event_OTEL_INFRA_NETWORK_SAMPLES, func() route.ColumnarBatch { return newotelInfraNetworkSamplesBatch() })
}
func (b *otelInfraNetworkSamplesBatch) FlattenTo(event *xatu.DecoratedEvent) error {
	p := event.GetOtelInfraNetworkSamples()
	if err := route.ValidateTelemetry(event, p); err != nil {
		return err
	}

	if err := infra.ValidateNumericPresence(p); err != nil {
		return err
	}

	b.UpdatedDateTime.Append(time.Now())
	b.EventDateTime.Append(event.GetEvent().GetDateTime().AsTime())
	route.AppendTelemetryEnvelope(p.GetEnvelope(), &b.NodeID, &b.ServiceName, &b.ProcessID, &b.EventSeq, &b.ContextID, &b.Mode, &b.SchemaVersion)
	b.ContractVersion.Append(p.GetContractVersion())
	b.WindowSeq.Append(p.GetWindowSeq())
	b.WindowStartMonoNs.Append(p.GetWindowStartMonoNs())
	b.WindowEndMonoNs.Append(p.GetWindowEndMonoNs())
	b.StartAnchorUnixNs.Append(p.GetStartAnchorUnixNs())
	b.StartAnchorMonoNs.Append(p.GetStartAnchorMonoNs())
	b.StartAnchorPairSpanNs.Append(p.GetStartAnchorPairSpanNs())
	b.AnchorUnixNs.Append(p.GetAnchorUnixNs())
	b.AnchorMonoNs.Append(p.GetAnchorMonoNs())
	b.AnchorPairSpanNs.Append(p.GetAnchorPairSpanNs())
	b.ClockContinuity.Append(p.GetClockContinuity())
	b.FragmentIndex.Append(p.GetFragmentIndex())
	b.FragmentCount.Append(p.GetFragmentCount())
	b.SourceResultsCount.Append(p.GetSourceResultsCount())
	b.SourceResultsSourceID.Append(p.GetSourceResultsSourceId())
	b.SourceResultsStatus.Append(p.GetSourceResultsStatus())
	b.SourceResultsExpectedPolls.Append(p.GetSourceResultsExpectedPolls())
	b.SourceResultsAttemptedPolls.Append(p.GetSourceResultsAttemptedPolls())
	b.SourceResultsMissedPolls.Append(p.GetSourceResultsMissedPolls())
	b.SourceResultsReason.Append(p.GetSourceResultsReason())
	b.ObservationsCount.Append(p.GetObservationsCount())
	b.ObservationsSourceID.Append(p.GetObservationsSourceId())
	b.ObservationsPollSeq.Append(p.GetObservationsPollSeq())
	b.ObservationsReadStartMonoNs.Append(p.GetObservationsReadStartMonoNs())
	b.ObservationsReadEndMonoNs.Append(p.GetObservationsReadEndMonoNs())
	b.ObservationsStatus.Append(p.GetObservationsStatus())
	b.ObservationsValuesCount.Append(p.GetObservationsValuesCount())
	b.ObservationsValues.Append(nullableUints(p.GetObservationsValues(), p.GetObservationsValuesMissing()))
	b.ObservationsValuesMissing.Append(p.GetObservationsValuesMissing())
	b.HostID.Append(p.GetHostId())
	b.ServiceVersion.Append(p.GetServiceVersion())
	b.appendMetadata(event)
	b.rows++

	return nil
}
