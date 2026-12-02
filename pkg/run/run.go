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
	"gopkg.in/yaml.v3"

	"github.com/ethpandaops/xatu/pkg/cannon"
	cannoncoordinator "github.com/ethpandaops/xatu/pkg/cannon/coordinator"
	"github.com/ethpandaops/xatu/pkg/clickhouse/migration"
	"github.com/ethpandaops/xatu/pkg/discovery"
	discoverycoordinator "github.com/ethpandaops/xatu/pkg/discovery/coordinator"
	"github.com/ethpandaops/xatu/pkg/mimicry"
	"github.com/ethpandaops/xatu/pkg/output"
	"github.com/ethpandaops/xatu/pkg/processor"
	"github.com/ethpandaops/xatu/pkg/relaymonitor"
	"github.com/ethpandaops/xatu/pkg/sentry"
	"github.com/ethpandaops/xatu/pkg/server"
)

type service interface {
	Start(ctx context.Context) error
}

// Run applies the ClickHouse schema when configured, then starts every
// service. It returns the first error a service returns, or nil once every
// service has stopped.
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
		svc, err := newService(ctx, log.WithField("service", config.Services[i].Name), &config.ClickHouse, &config.Services[i])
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

	errs := make(chan error, len(services))

	for _, svc := range services {
		go func() {
			errs <- svc.Start(ctx)
		}()
	}

	for range services {
		if err := <-errs; err != nil {
			return err
		}
	}

	return nil
}

func newService(ctx context.Context, log *logrus.Entry, clickHouse *ClickHouseConfig, config *ServiceConfig) (service, error) {
	switch config.Type {
	case ServiceTypeServer:
		return newServer(ctx, log, clickHouse, config)
	case ServiceTypeCannon:
		return newCannon(ctx, log, clickHouse, config)
	case ServiceTypeSentry:
		return newSentry(ctx, log, clickHouse, config)
	case ServiceTypeMimicry:
		return newMimicry(ctx, log, clickHouse, config)
	case ServiceTypeRelayMonitor:
		return newRelayMonitor(ctx, log, clickHouse, config)
	case ServiceTypeDiscovery:
		return newDiscovery(ctx, log, clickHouse, config)
	default:
		return nil, fmt.Errorf("unknown service type %q", config.Type)
	}
}

func newServer(ctx context.Context, log *logrus.Entry, clickHouse *ClickHouseConfig, config *ServiceConfig) (service, error) {
	conf := &server.Config{}
	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	conf.Services.EventIngester.Enabled = true
	conf.Services.EventIngester.ClientNameSalt = config.Name

	if err := config.Config.Unmarshal(conf); err != nil {
		return nil, err
	}

	outputs, err := withClickHouseOutput(clickHouse, "server", processor.ShippingMethodSync, conf.Services.EventIngester.Outputs)
	if err != nil {
		return nil, err
	}

	conf.Services.EventIngester.Outputs = outputs
	conf.MetricsAddr = ""

	return server.NewXatu(ctx, log, conf, nil)
}

func newCannon(ctx context.Context, log *logrus.Entry, clickHouse *ClickHouseConfig, config *ServiceConfig) (service, error) {
	conf := &cannon.Config{}
	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	conf.Name = config.Name
	conf.Coordinator.Type = cannoncoordinator.TypeClickHouse
	conf.Coordinator.ClickHouse.DSN = clickHouse.DSN

	if err := config.Config.Unmarshal(conf); err != nil {
		return nil, err
	}

	outputs, err := withClickHouseOutput(clickHouse, "", processor.ShippingMethodSync, conf.Outputs)
	if err != nil {
		return nil, err
	}

	conf.Outputs = outputs
	conf.MetricsAddr = ""

	return cannon.New(ctx, log, conf, nil)
}

func newSentry(ctx context.Context, log *logrus.Entry, clickHouse *ClickHouseConfig, config *ServiceConfig) (service, error) {
	raw, err := config.Config.Bytes()
	if err != nil {
		return nil, err
	}

	conf, err := sentry.ParseConfig(raw)
	if err != nil {
		return nil, err
	}

	if conf.Name == "" {
		conf.Name = config.Name
	}

	outputs, err := withClickHouseOutput(clickHouse, "sentry", processor.ShippingMethodAsync, conf.Outputs)
	if err != nil {
		return nil, err
	}

	conf.Outputs = outputs
	conf.MetricsAddr = ""

	return sentry.New(ctx, log, conf, &sentry.Override{})
}

func newMimicry(ctx context.Context, log *logrus.Entry, clickHouse *ClickHouseConfig, config *ServiceConfig) (service, error) {
	conf := &mimicry.Config{}
	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	conf.Name = config.Name

	if err := config.Config.Unmarshal(conf); err != nil {
		return nil, err
	}

	outputs, err := withClickHouseOutput(clickHouse, "mimicry", processor.ShippingMethodAsync, conf.Outputs)
	if err != nil {
		return nil, err
	}

	conf.Outputs = outputs
	conf.MetricsAddr = ""

	return mimicry.New(ctx, log, conf, nil)
}

func newRelayMonitor(ctx context.Context, log *logrus.Entry, clickHouse *ClickHouseConfig, config *ServiceConfig) (service, error) {
	conf := &relaymonitor.Config{Name: config.Name}

	if err := config.Config.Unmarshal(conf); err != nil {
		return nil, err
	}

	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	outputs, err := withClickHouseOutput(clickHouse, "relay_monitor", processor.ShippingMethodAsync, conf.Outputs)
	if err != nil {
		return nil, err
	}

	conf.Outputs = outputs
	conf.MetricsAddr = ""

	return relaymonitor.New(ctx, log, conf, nil)
}

func newDiscovery(ctx context.Context, log *logrus.Entry, clickHouse *ClickHouseConfig, config *ServiceConfig) (service, error) {
	conf := &discovery.Config{}
	if err := defaults.Set(conf); err != nil {
		return nil, err
	}

	conf.Coordinator.Type = discoverycoordinator.TypeClickHouse
	conf.Coordinator.ClickHouse.DSN = clickHouse.DSN

	if err := config.Config.Unmarshal(conf); err != nil {
		return nil, err
	}

	outputs, err := withClickHouseOutput(clickHouse, "discovery", processor.ShippingMethodAsync, conf.Outputs)
	if err != nil {
		return nil, err
	}

	conf.Outputs = outputs
	conf.MetricsAddr = ""

	return discovery.New(ctx, log, conf, nil)
}

// withClickHouseOutput puts a ClickHouse output to the shared database ahead
// of outputs. Services that hand over one event at a time ship
// asynchronously, so their events reach ClickHouse in batches.
func withClickHouseOutput(clickHouse *ClickHouseConfig, metricsSubsystem string, shippingMethod processor.ShippingMethod, outputs []output.Config) ([]output.Config, error) {
	raw, err := yaml.Marshal(map[string]any{
		"name":           "clickhouse",
		"type":           "clickhouse",
		"shippingMethod": string(shippingMethod),
		"config": map[string]any{
			"dsn":              clickHouse.DSN,
			"metricsSubsystem": metricsSubsystem,
			"defaults": map[string]any{
				"insertSettings": clickHouse.InsertSettings,
			},
		},
	})
	if err != nil {
		return nil, err
	}

	var out output.Config
	if err := yaml.Unmarshal(raw, &out); err != nil {
		return nil, err
	}

	return append([]output.Config{out}, outputs...), nil
}
