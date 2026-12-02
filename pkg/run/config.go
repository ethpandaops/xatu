package run

import (
	"errors"
	"fmt"
)

type ServiceType string

const (
	ServiceTypeServer       ServiceType = "server"
	ServiceTypeCannon       ServiceType = "cannon"
	ServiceTypeSentry       ServiceType = "sentry"
	ServiceTypeMimicry      ServiceType = "mimicry"
	ServiceTypeRelayMonitor ServiceType = "relay-monitor"
	ServiceTypeDiscovery    ServiceType = "discovery"
)

type Config struct {
	LoggingLevel string `yaml:"logging" default:"info"`
	// MetricsAddr serves the metrics of every service.
	MetricsAddr string `yaml:"metricsAddr" default:":9090"`

	ClickHouse ClickHouseConfig `yaml:"clickhouse"`

	Services []ServiceConfig `yaml:"services"`
}

type ClickHouseConfig struct {
	// DSN of the database every service writes to, such as
	// clickhouse://default:password@localhost:9000/mainnet.
	DSN string `yaml:"dsn"`
	// Migrate applies the embedded schema to the DSN's database before any
	// service starts.
	Migrate bool `yaml:"migrate" default:"true"`
	// InsertSettings are ClickHouse settings added to every service's
	// INSERTs. Canonical tables default to insert_quorum=auto, which a
	// single replica never satisfies, so a single-node ClickHouse needs
	// insert_quorum: 0 here.
	InsertSettings map[string]any `yaml:"insertSettings"`
}

type ServiceConfig struct {
	Name string      `yaml:"name"`
	Type ServiceType `yaml:"type"`
	// Config takes the same keys as the config file of `xatu <type>`.
	Config *RawMessage `yaml:"config"`
}

func (c *Config) Validate() error {
	if c.ClickHouse.DSN == "" {
		return errors.New("clickhouse.dsn is required")
	}

	if len(c.Services) == 0 {
		return errors.New("at least one service is required")
	}

	names := make(map[string]bool, len(c.Services))
	types := make(map[ServiceType]bool, len(c.Services))

	for _, service := range c.Services {
		if service.Name == "" {
			return errors.New("services[].name is required")
		}

		if names[service.Name] {
			return fmt.Errorf("service name %q is used more than once", service.Name)
		}

		switch service.Type {
		case ServiceTypeServer, ServiceTypeCannon, ServiceTypeSentry,
			ServiceTypeMimicry, ServiceTypeRelayMonitor, ServiceTypeDiscovery:
		default:
			return fmt.Errorf("service %q has unknown type %q", service.Name, service.Type)
		}

		if types[service.Type] {
			return fmt.Errorf("only one %s service is supported", service.Type)
		}

		names[service.Name] = true
		types[service.Type] = true
	}

	return nil
}
