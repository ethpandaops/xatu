package coordinator

import (
	"errors"
	"fmt"
)

const (
	TypeGRPC       = "grpc"
	TypeClickHouse = "clickhouse"
)

type Config struct {
	// Type selects where cannon locations are kept: "grpc" (a xatu server
	// coordinator) or "clickhouse" (a table in ClickHouse).
	Type    string            `yaml:"type" default:"grpc"`
	Address string            `yaml:"address"`
	Headers map[string]string `yaml:"headers"`
	TLS     bool              `yaml:"tls" default:"false"`

	ClickHouse ClickHouseConfig `yaml:"clickhouse"`
}

type ClickHouseConfig struct {
	// DSN of the database that holds the cannon_location table, such as
	// clickhouse://default:password@localhost:9000/mainnet.
	DSN string `yaml:"dsn"`
}

func (c *Config) Validate() error {
	switch c.Type {
	case TypeGRPC, "":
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
