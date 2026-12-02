package coordinator

import (
	"errors"
	"fmt"
	"time"
)

const (
	TypeXatu       = "xatu"
	TypeClickHouse = "clickhouse"
)

type Config struct {
	// Type selects where node records are kept: "xatu" (a xatu server
	// coordinator) or "clickhouse" (a table in ClickHouse).
	Type                     string            `yaml:"type" default:"xatu"`
	Address                  string            `yaml:"address"`
	Headers                  map[string]string `yaml:"headers"`
	TLS                      bool              `yaml:"tls" default:"false"`
	MaxQueueSize             int               `yaml:"maxQueueSize" default:"51200"`
	BatchTimeout             time.Duration     `yaml:"batchTimeout" default:"5s"`
	ExportTimeout            time.Duration     `yaml:"exportTimeout" default:"30s"`
	MaxExportBatchSize       int               `yaml:"maxExportBatchSize" default:"512"`
	ConcurrentExecutionPeers int32             `yaml:"concurrentExecutionPeers" default:"100"`
	ConcurrentConsensusPeers int32             `yaml:"concurrentConsensusPeers" default:"100"`

	ClickHouse ClickHouseConfig `yaml:"clickhouse"`
}

type ClickHouseConfig struct {
	// DSN of the database that holds the discovery_node_record table, such as
	// clickhouse://default:password@localhost:9000/mainnet.
	DSN string `yaml:"dsn"`
}

func (c *Config) Validate() error {
	switch c.Type {
	case TypeXatu, "":
		if c.Address == "" {
			return errors.New("address is required")
		}
	case TypeClickHouse:
		if c.ClickHouse.DSN == "" {
			return errors.New("clickhouse.dsn is required")
		}
	default:
		return fmt.Errorf("unknown coordinator type %q", c.Type)
	}

	return nil
}
