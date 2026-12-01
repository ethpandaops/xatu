package sentry

import (
	"context"
	"fmt"

	"github.com/prometheus/client_golang/prometheus"

	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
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

	receiver, err := otlp.NewReceiver(s.log, s.Config.OTLP, s.otlpClientMeta, s.sendDecoratedEvent, metrics, pq.Converters()...)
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

	return s.createNewClientMeta(ctx)
}
