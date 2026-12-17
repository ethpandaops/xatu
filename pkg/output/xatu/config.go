package xatu

import (
	"errors"
	"time"
)

type Config struct {
	Address            string            `yaml:"address"`
	Headers            map[string]string `yaml:"headers"`
	TLS                bool              `yaml:"tls" default:"false"`
	MaxQueueSize       int               `yaml:"maxQueueSize" default:"51200"`
	BatchTimeout       time.Duration     `yaml:"batchTimeout" default:"5s"`
	ExportTimeout      time.Duration     `yaml:"exportTimeout" default:"30s"`
	MaxExportBatchSize int               `yaml:"maxExportBatchSize" default:"512"`
	Workers            int               `yaml:"workers" default:"1"`
	Retry              RetryConfig       `yaml:"retry"`
	KeepAlive          KeepAliveConfig   `yaml:"keepAlive"`
}

type KeepAliveConfig struct {
	Enabled *bool         `yaml:"enabled" default:"true"`
	Time    time.Duration `yaml:"time" default:"150s"`
	Timeout time.Duration `yaml:"timeout" default:"30s"`
}

func (c *Config) Validate() error {
	if c.Address == "" {
		return errors.New("address is required")
	}

	if c.Retry.AttemptTimeout < 0 {
		return errors.New("retry.attemptTimeout must not be negative")
	}

	return nil
}

type RetryConfig struct {
	Enabled     bool          `yaml:"enabled" default:"true"`
	Scalar      time.Duration `yaml:"scalar" default:"0.5s"`
	MaxAttempts int           `yaml:"maxAttempts" default:"3"`
	// AttemptTimeout bounds each attempt so a stalled call is retried within
	// exportTimeout instead of using all of it. 0s lets an attempt run until exportTimeout.
	AttemptTimeout time.Duration `yaml:"attemptTimeout" default:"0s"`
}
