package mimicry

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"os"
	"os/signal"
	"runtime"
	"syscall"
	"time"

	//nolint:gosec // only exposed if pprofAddr config is set
	_ "net/http/pprof"

	"github.com/beevik/ntp"
	"github.com/go-co-op/gocron/v2"
	"github.com/google/uuid"
	"github.com/prometheus/client_golang/prometheus/promhttp"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/internal/rpcbootstrap"
	"github.com/ethpandaops/xatu/pkg/mimicry/coordinator"
	"github.com/ethpandaops/xatu/pkg/mimicry/p2p/handler"
	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/output"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

const unknown = "unknown"

type Mimicry struct {
	Config *Config

	sinks []output.Sink

	// sinkSuppress is parallel to sinks and rate-limits per-sink send failure logs.
	sinkSuppress []observability.Suppressor

	coordinator coordinator.Coordinator

	clockDrift time.Duration

	log observability.ContextualLogger

	id uuid.UUID

	metrics *Metrics

	startupTime time.Time
}

func New(ctx context.Context, log observability.ContextualLogger, config *Config, overrides *Override) (*Mimicry, error) {
	if config == nil {
		return nil, errors.New("config is required")
	}

	if err := config.Validate(); err != nil {
		return nil, err
	}

	if overrides != nil {
		if err := config.ApplyOverrides(overrides, log); err != nil {
			return nil, fmt.Errorf("failed to apply overrides: %w", err)
		}
	}

	if config.Ethereum.BootstrapRPCURL != "" {
		if err := rpcbootstrap.Validate(ctx, log, config.Ethereum.BootstrapRPCURL); err != nil {
			return nil, fmt.Errorf("validate ethereum.bootstrapRpcUrl: %w", err)
		}
	}

	sinks, err := config.CreateSinks(log)
	if err != nil {
		return nil, err
	}

	mimicry := &Mimicry{
		Config:       config,
		sinks:        sinks,
		sinkSuppress: observability.NewSuppressors(len(sinks), 10*time.Second),
		clockDrift:   time.Duration(0),
		log:          log,
		id:           uuid.New(),
		metrics:      NewMetrics("xatu_mimicry"),
		startupTime:  time.Now(),
	}

	mimicry.coordinator, err = coordinator.NewCoordinator(ctx, config.Name, config.Coordinator.Type, config.Coordinator.Config, &handler.Peer{
		CreateNewClientMeta: mimicry.createNewClientMeta,
		DecoratedEvent:      mimicry.handleNewDecoratedEvent,
	}, config.CaptureDelay, &config.Ethereum, log)
	if err != nil {
		return nil, err
	}

	return mimicry, nil
}

func (m *Mimicry) Start(ctx context.Context) error {
	if err := m.ServeMetrics(ctx); err != nil {
		return err
	}

	if m.Config.PProfAddr != nil {
		if err := m.ServePProf(ctx); err != nil {
			return err
		}
	}

	if m.Config.ProbeAddr != nil {
		if err := m.ServeProbe(ctx); err != nil {
			return err
		}
	}

	m.log.
		WithField("version", xatu.Full()).
		WithField("id", m.id.String()).WithContext(ctx).
		Info("Starting Xatu in mimicry mode")

	if err := m.startCrons(ctx); err != nil {
		m.log.WithError(err).WithContext(ctx).Fatal("Failed to start crons")
	}

	for _, sink := range m.sinks {
		if err := sink.Start(ctx); err != nil {
			return err
		}
	}

	if err := m.coordinator.Start(ctx); err != nil {
		return err
	}

	cancel := make(chan os.Signal, 1)
	signal.Notify(cancel, syscall.SIGTERM, syscall.SIGINT)

	sig := <-cancel
	m.log.WithContext(ctx).Printf("Caught signal: %v", sig)

	m.log.WithContext(ctx).Printf("Flushing sinks")

	for _, sink := range m.sinks {
		if err := sink.Stop(ctx); err != nil {
			return err
		}
	}

	return nil
}

func (m *Mimicry) ServeMetrics(ctx context.Context) error {
	if m.Config.MetricsAddr == "" {
		return nil
	}

	go func() {
		sm := http.NewServeMux()
		sm.Handle("/metrics", promhttp.Handler())

		server := &http.Server{
			Addr:              m.Config.MetricsAddr,
			ReadHeaderTimeout: 15 * time.Second,
			Handler:           sm,
		}

		m.log.WithContext(ctx).Infof("Serving metrics at %s", m.Config.MetricsAddr)

		if err := server.ListenAndServe(); err != nil {
			m.log.WithContext(ctx).Fatal(err)
		}
	}()

	return nil
}

func (m *Mimicry) ServePProf(ctx context.Context) error {
	pprofServer := &http.Server{
		Addr:              *m.Config.PProfAddr,
		ReadHeaderTimeout: 120 * time.Second,
	}

	go func() {
		m.log.WithContext(ctx).Infof("Serving pprof at %s", *m.Config.PProfAddr)

		if err := pprofServer.ListenAndServe(); err != nil {
			m.log.WithContext(ctx).Fatal(err)
		}
	}()

	return nil
}

func (m *Mimicry) ServeProbe(ctx context.Context) error {
	probeServer := &http.Server{
		Addr:              *m.Config.ProbeAddr,
		ReadHeaderTimeout: 120 * time.Second,
		Handler: http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			if time.Since(m.startupTime) > m.Config.CaptureDelay {
				w.WriteHeader(http.StatusOK)
				_, err := w.Write([]byte("OK"))
				if err != nil {
					m.log.WithContext(ctx).Error("Failed to write response: ", err)
				}
			} else {
				w.WriteHeader(http.StatusServiceUnavailable)
				_, err := w.Write([]byte("Service is not ready yet"))
				if err != nil {
					m.log.WithContext(ctx).Error("Failed to write response: ", err)
				}
			}
		}),
	}

	go func() {
		m.log.WithContext(ctx).Infof("Serving probe at %s", *m.Config.ProbeAddr)

		if err := probeServer.ListenAndServe(); err != nil {
			m.log.WithContext(ctx).Fatal(err)
		}
	}()

	return nil
}

func (m *Mimicry) createNewClientMeta(ctx context.Context) (*xatu.ClientMeta, error) {
	return &xatu.ClientMeta{
		Name:           m.Config.Name,
		Version:        xatu.Short(),
		Id:             m.id.String(),
		Implementation: xatu.Implementation,
		ModuleName:     xatu.ModuleName_EL_MIMICRY,
		Os:             runtime.GOOS,
		ClockDrift:     uint64(m.clockDrift.Milliseconds()),
		ClockDriftMs:   wrapperspb.Int64(m.clockDrift.Milliseconds()),
		Labels:         m.Config.Labels,
	}, nil
}

func (m *Mimicry) startCrons(ctx context.Context) error {
	c, err := gocron.NewScheduler(gocron.WithLocation(time.Local))
	if err != nil {
		return err
	}

	if _, err := c.NewJob(
		gocron.DurationJob(5*time.Minute),
		gocron.NewTask(
			func(ctx context.Context) {
				if err := m.syncClockDrift(ctx); err != nil {
					m.log.WithError(err).WithContext(ctx).Error("Failed to sync clock drift")
				}
			},
			ctx,
		),
		gocron.WithStartAt(gocron.WithStartImmediately()),
	); err != nil {
		return err
	}

	c.Start()

	return nil
}

func (m *Mimicry) syncClockDrift(ctx context.Context) error {
	response, err := ntp.Query(m.Config.NTPServer)
	if err != nil {
		return err
	}

	err = response.Validate()
	if err != nil {
		return err
	}

	m.clockDrift = response.ClockOffset.Round(time.Millisecond)
	m.log.WithField("drift", m.clockDrift).WithContext(ctx).Info("Updated clock drift")

	return err
}

func (m *Mimicry) handleNewDecoratedEvent(ctx context.Context, event *xatu.DecoratedEvent) error {
	network := event.GetMeta().GetClient().GetEthereum().GetNetwork().GetId()
	networkStr := fmt.Sprintf("%d", network)

	if networkStr == "" || networkStr == "0" {
		networkStr = unknown
	}

	eventType := event.GetEvent().GetName().String()
	if eventType == "" {
		eventType = unknown
	}

	m.metrics.AddDecoratedEvent(1, eventType, networkStr)

	for i, sink := range m.sinks {
		err := sink.HandleNewDecoratedEvent(ctx, event)
		if err == nil {
			continue
		}

		ok, suppressed := m.sinkSuppress[i].Allow(time.Now())
		if !ok {
			continue
		}

		m.log.
			WithError(err).
			WithField("sink", sink.Type()).
			WithField("event_type", eventType).
			WithField("suppressed", suppressed).
			WithContext(ctx).
			Error("Failed to send event to sink")
	}

	return nil
}
