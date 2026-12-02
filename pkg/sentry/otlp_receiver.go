package sentry

import (
	"context"
	"errors"
	"fmt"

	"github.com/prometheus/client_golang/prometheus"

	xatuoutput "github.com/ethpandaops/xatu/pkg/output/xatu"
	"github.com/ethpandaops/xatu/pkg/processor"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/cl"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/infra"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp/pq"
)

func (s *Sentry) startOTLPReceiver(ctx context.Context) error {
	if !s.Config.OTLP.Enabled {
		return nil
	}

	metrics, err := otlp.NewMetrics("xatu_sentry", prometheus.DefaultRegisterer)
	if err != nil {
		return fmt.Errorf("failed to register otlp metrics: %w", err)
	}

	receiver, err := otlp.NewReceiver(s.log, s.Config.OTLP, s.otlpClientMeta, s.admitOTLPEvent, metrics, append(append(pq.Converters(), cl.Converters()...), infra.Converters()...)...)
	if err != nil {
		return err
	}

	if err := receiver.Start(ctx); err != nil {
		return err
	}

	s.addShutdownFunc(receiver.Stop)

	return nil
}

func (s *Sentry) otlpClientMeta(ctx context.Context) (*xatu.ClientMeta, error) {
	if err := s.beacon.Metadata().Ready(ctx); err != nil {
		return nil, err
	}

	return s.createNewClientMeta(ctx, 0)
}

func (s *Sentry) admitOTLPEvent(ctx context.Context, event *xatu.DecoratedEvent) otlp.Admission {
	s.recordDecoratedEvent(event)

	var admitted, unknown, rejected, retryable bool

	for i, sink := range s.sinks {
		if ctx.Err() != nil {
			rejected, retryable = true, true

			break
		}

		xatuSink, ok := sink.(*xatuoutput.Xatu)
		if !ok {
			unknown = true

			if err := sink.HandleNewDecoratedEvent(ctx, event); err != nil {
				s.logSinkError(ctx, i, event, err)
			}

			continue
		}

		outcome, err := xatuSink.AdmitDecoratedEvent(ctx, event)
		if err != nil {
			s.logSinkError(ctx, i, event, err)
		}

		switch outcome {
		case xatuoutput.AdmissionAdmitted:
			admitted = true
		case xatuoutput.AdmissionFiltered:
		case xatuoutput.AdmissionRejected:
			rejected = true
			retryable = retryable || errors.Is(err, processor.ErrQueueFull) || errors.Is(err, processor.ErrShuttingDown)
		case xatuoutput.AdmissionUnknown:
			unknown = true
		}
	}

	switch {
	case rejected && (admitted || unknown):
		return otlp.AdmissionIncomplete
	case retryable:
		return otlp.AdmissionUnavailable
	case rejected:
		return otlp.AdmissionRejected
	case unknown || len(s.sinks) == 0:
		return otlp.AdmissionUnknown
	case admitted:
		return otlp.AdmissionAdmitted
	default:
		return otlp.AdmissionFiltered
	}
}
