package otlp

import "errors"

// Config configures the OTLP logs receiver for client telemetry events.
type Config struct {
	// Enabled turns the receiver on.
	Enabled bool `yaml:"enabled" default:"false"`
	// GRPCAddr is the listen address of the OTLP LogsService over gRPC; empty
	// disables it.
	GRPCAddr string `yaml:"grpcAddr" default:":4317"`
	// HTTPAddr is the listen address of OTLP/HTTP protobuf logs at /v1/logs;
	// empty disables it.
	HTTPAddr string `yaml:"httpAddr" default:":4318"`
}

// Validate checks an enabled receiver has an address to listen on.
func (c *Config) Validate() error {
	if c.Enabled && c.GRPCAddr == "" && c.HTTPAddr == "" {
		return errors.New("otlp: grpcAddr or httpAddr is required when enabled")
	}

	return nil
}
