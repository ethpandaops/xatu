// Package run runs several xatu services in one process from one config,
// all writing to one ClickHouse database.
package run

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"time"

	"github.com/creasty/defaults"
	"github.com/prometheus/client_golang/prometheus/promhttp"
	"github.com/sirupsen/logrus"
	"golang.org/x/sync/errgroup"
	"gopkg.in/yaml.v3"

	"github.com/ethpandaops/xatu/pkg/cannon"
	"github.com/ethpandaops/xatu/pkg/cannon/coordinator"
	"github.com/ethpandaops/xatu/pkg/clickhouse/migration"
	"github.com/ethpandaops/xatu/pkg/output"
	"github.com/ethpandaops/xatu/pkg/server"
)

type service interface {
	Start(ctx context.Context) error
}

// Run applies the ClickHouse schema when configured, then starts every
// service and blocks until they have all stopped.
func Run(ctx context.Context, log *logrus.Logger, config *Config) error {
	if err := config.Validate(); err != nil {
		return err
	}

	if config.ClickHouse.Migrate {
		if err := migration.Up(log, config.ClickHouse.DSN); err != nil {
			return err
		}
	}

	services := make([]service, 0, len(config.Services))

	for i := range config.Services {
		svc, err := newService(ctx, log.WithField("service", config.Services[i].Name), config.ClickHouse.DSN, &config.Services[i])
		if err != nil {
			return fmt.Errorf("creating service %q: %w", config.Services[i].Name, err)
		}

		services = append(services, svc)
	}

	mux := http.NewServeMux()
	mux.Handle("/metrics", promhttp.Handler())

	metrics := &http.Server{Addr: config.MetricsAddr, Handler: mux, ReadHeaderTimeout: 15 * time.Second}

	go func() {
		if err := metrics.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
			log.WithError(err).Error("Metrics server stopped")
		}
	}()

	defer func() {
		if err := metrics.Shutdown(context.Background()); err != nil {
			log.WithError(err).Warn("Failed to stop metrics server")
		}
	}()

	g, gctx := errgroup.WithContext(ctx)

	for _, svc := range services {
		g.Go(func() error {
			return svc.Start(gctx)
		})
	}

	return g.Wait()
}

func newService(ctx context.Context, log *logrus.Entry, dsn string, config *ServiceConfig) (service, error) {
	switch config.Type {
	case ServiceTypeServer:
		return newServer(ctx, log, dsn, config)
	case ServiceTypeCannon:
		return newCannon(ctx, log, dsn, config)
	default:
		return nil, fmt.Errorf("unknown service type %q", config.Type)
	}
}

func newServer(ctx context.Context, log *logrus.Entry, dsn string, config *ServiceConfig) (service, error) {
	conf := &server.Config{}
	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	conf.Services.EventIngester.Enabled = true
	conf.Services.EventIngester.ClientNameSalt = config.Name

	if err := config.Config.Unmarshal(conf); err != nil {
		return nil, err
	}

	out, err := clickHouseOutput(dsn, "server")
	if err != nil {
		return nil, err
	}

	conf.Services.EventIngester.Outputs = append([]output.Config{out}, conf.Services.EventIngester.Outputs...)
	conf.MetricsAddr = ""

	return server.NewXatu(ctx, log, conf, nil)
}

func newCannon(ctx context.Context, log *logrus.Entry, dsn string, config *ServiceConfig) (service, error) {
	conf := &cannon.Config{}
	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	conf.Name = config.Name
	conf.Coordinator.Type = coordinator.TypeClickHouse
	conf.Coordinator.ClickHouse.DSN = dsn

	if err := config.Config.Unmarshal(conf); err != nil {
		return nil, err
	}

	out, err := clickHouseOutput(dsn, "")
	if err != nil {
		return nil, err
	}

	conf.Outputs = append([]output.Config{out}, conf.Outputs...)
	conf.MetricsAddr = ""

	return cannon.New(ctx, log, conf, nil)
}

func clickHouseOutput(dsn, metricsSubsystem string) (output.Config, error) {
	raw, err := yaml.Marshal(map[string]any{
		"name":           "clickhouse",
		"type":           "clickhouse",
		"shippingMethod": "sync",
		"config": map[string]any{
			"dsn":              dsn,
			"metricsSubsystem": metricsSubsystem,
		},
	})
	if err != nil {
		return output.Config{}, err
	}

	var out output.Config
	if err := yaml.Unmarshal(raw, &out); err != nil {
		return output.Config{}, err
	}

	return out, nil
}
