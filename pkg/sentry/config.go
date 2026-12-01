package sentry

import (
	"errors"
	"fmt"
	"time"

	"github.com/creasty/defaults"
	"github.com/ethpandaops/beacon/pkg/human"

	"github.com/ethpandaops/xatu/pkg/configenv"
	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/output"
	"github.com/ethpandaops/xatu/pkg/processor"
	"github.com/ethpandaops/xatu/pkg/sentry/ethereum"
	"github.com/ethpandaops/xatu/pkg/sentry/execution"
	"github.com/ethpandaops/xatu/pkg/sentry/otlp"
)

type Config struct {
	// Preset is the name of the preset to use
	Preset string `yaml:"preset"`

	LoggingLevel string  `yaml:"logging" default:"info"`
	MetricsAddr  string  `yaml:"metricsAddr" default:":9090"`
	PProfAddr    *string `yaml:"pprofAddr"`

	// The name of the sentry
	Name string `yaml:"name"`

	// Ethereum configuration
	Ethereum ethereum.Config `yaml:"ethereum"`

	// Execution client configuration
	Execution *execution.Config `yaml:"execution" default:"{\"enabled\": false}"`

	// Outputs configuration
	Outputs []output.Config `yaml:"outputs"`

	// Labels configures the sentry with labels
	Labels map[string]string `yaml:"labels"`

	// SourceHostID is an optional operator host identity for source-clock mapping.
	// It must identify the sentry host, not the remote beacon node or container.
	SourceHostID string `yaml:"sourceHostId"`

	// NTP Server to use for clock drift correction
	NTPServer string `yaml:"ntpServer" default:"time.google.com"`

	// ForkChoice configuration
	ForkChoice *ForkChoiceConfig `yaml:"forkChoice" default:"{\"enabled\": false}"`

	// BeaconCommittees configuration
	BeaconCommittees *BeaconCommitteesConfig `yaml:"beaconCommittees" default:"{\"enabled\": false}"`

	// AttestationData configuration
	AttestationData *AttestationDataConfig `yaml:"attestationData" default:"{\"enabled\": false}"`

	// ProposerDuty configuration
	ProposerDuty *ProposerDutyConfig `yaml:"proposerDuty" default:"{\"enabled\": true}"`

	// ValidatorBlock configuration
	ValidatorBlock *ValidatorBlockConfig `yaml:"validatorBlock" default:"{\"enabled\": false}"`

	// BeaconBlob configuration
	BeaconBlob *BeaconBlobConfig `yaml:"beaconBlob" default:"{\"enabled\": false}"`

	// OTLP configures the OTLP logs receiver for client telemetry events
	OTLP *otlp.Config `yaml:"otlp" default:"{\"enabled\": false}"`

	// Tracing configuration
	Tracing observability.TracingConfig `yaml:"tracing"`
}

// DefaultConfig returns a Config with every default applied.
func DefaultConfig() (*Config, error) {
	config := &Config{}

	if err := defaults.Set(config); err != nil {
		return nil, err
	}

	return config, nil
}

// ParseConfig applies the defaults first, then the YAML document on top of them.
func ParseConfig(data []byte) (*Config, error) {
	config, err := DefaultConfig()
	if err != nil {
		return nil, err
	}

	type plain Config

	if err := configenv.Decode(data, (*plain)(config)); err != nil {
		return nil, err
	}

	if err := config.defaultNilSubConfigs(); err != nil {
		return nil, err
	}

	return config, nil
}

// defaultNilSubConfigs gives sub-configs left nil, e.g. by an explicit YAML null, their defaults.
func (c *Config) defaultNilSubConfigs() error {
	d, err := DefaultConfig()
	if err != nil {
		return err
	}

	if c.Execution == nil {
		c.Execution = d.Execution
	}

	if c.ForkChoice == nil {
		c.ForkChoice = d.ForkChoice
	}

	if c.BeaconCommittees == nil {
		c.BeaconCommittees = d.BeaconCommittees
	}

	if c.AttestationData == nil {
		c.AttestationData = d.AttestationData
	}

	if c.ProposerDuty == nil {
		c.ProposerDuty = d.ProposerDuty
	}

	if c.ValidatorBlock == nil {
		c.ValidatorBlock = d.ValidatorBlock
	}

	if c.BeaconBlob == nil {
		c.BeaconBlob = d.BeaconBlob
	}

	if c.OTLP == nil {
		c.OTLP = d.OTLP
	}

	return nil
}

func (c *Config) Validate() error {
	if err := c.Ethereum.Validate(); err != nil {
		return err
	}

	for _, output := range c.Outputs {
		if err := output.Validate(); err != nil {
			return fmt.Errorf("output %s: %w", output.Name, err)
		}
	}

	if err := c.ForkChoice.Validate(); err != nil {
		return fmt.Errorf("invalid forkChoice config: %w", err)
	}

	if c.Execution != nil && c.Execution.Enabled {
		if err := c.Execution.Validate(); err != nil {
			return fmt.Errorf("invalid execution config: %w", err)
		}
	}

	if err := c.OTLP.Validate(); err != nil {
		return fmt.Errorf("invalid otlp config: %w", err)
	}

	if err := c.Tracing.Validate(); err != nil {
		return fmt.Errorf("invalid tracing config: %w", err)
	}

	return nil
}

func (c *Config) CreateSinks(log observability.ContextualLogger) ([]output.Sink, error) {
	sinks := make([]output.Sink, len(c.Outputs))

	for i, out := range c.Outputs {
		if out.ShippingMethod == nil {
			shippingMethod := processor.ShippingMethodAsync
			out.ShippingMethod = &shippingMethod
		}

		sink, err := output.NewSink(out.Name,
			out.SinkType,
			out.Config,
			log,
			&out.FilterConfig,
			*out.ShippingMethod,
		)
		if err != nil {
			return nil, err
		}

		sinks[i] = sink
	}

	return sinks, nil
}

type ForkChoiceConfig struct {
	Enabled bool `yaml:"enabled" default:"false"`

	OnReOrgEvent struct {
		Enabled bool `yaml:"enabled" default:"false"`
	} `yaml:"onReOrgEvent"`

	Interval struct {
		Enabled bool           `yaml:"enabled" default:"false"`
		Every   human.Duration `yaml:"every" default:"12s"`
	} `yaml:"interval"`

	At struct {
		Enabled   bool             `yaml:"enabled" default:"false"`
		SlotTimes []human.Duration `yaml:"slotTimes"`
	} `yaml:"at"`
}

func (f *ForkChoiceConfig) Validate() error {
	if f.At.Enabled {
		if len(f.At.SlotTimes) == 0 {
			return errors.New("at.slotTimes must be provided when at.enabled is true")
		}

		for _, slotTime := range f.At.SlotTimes {
			if slotTime.Duration > 12*time.Second {
				return errors.New("at.slotTimes must be less than 12s")
			}
		}
	}

	return nil
}

type AttestationDataConfig struct {
	Enabled bool `yaml:"enabled" default:"false"`

	AllCommittees bool `yaml:"allCommittees" default:"false"`

	Interval struct {
		Enabled bool           `yaml:"enabled" default:"false"`
		Every   human.Duration `yaml:"every" default:"12s"`
	} `yaml:"interval"`

	At struct {
		Enabled   bool             `yaml:"enabled" default:"false"`
		SlotTimes []human.Duration `yaml:"slotTimes"`
	} `yaml:"at"`
}

func (f *AttestationDataConfig) Validate() error {
	if f.At.Enabled {
		if len(f.At.SlotTimes) == 0 {
			return errors.New("at.slotTimes must be provided when at.enabled is true")
		}

		for _, slotTime := range f.At.SlotTimes {
			if slotTime.Duration > 12*time.Second {
				return errors.New("at.slotTimes must be less than 12s")
			}
		}
	}

	return nil
}

type ValidatorBlockConfig struct {
	Enabled bool `yaml:"enabled" default:"false"`

	Interval struct {
		Enabled bool           `yaml:"enabled" default:"false"`
		Every   human.Duration `yaml:"every" default:"12s"`
	} `yaml:"interval"`

	At struct {
		Enabled   bool             `yaml:"enabled" default:"false"`
		SlotTimes []human.Duration `yaml:"slotTimes"`
	} `yaml:"at"`
}

func (f *ValidatorBlockConfig) Validate() error {
	if f.At.Enabled {
		if len(f.At.SlotTimes) == 0 {
			return errors.New("at.slotTimes must be provided when at.enabled is true")
		}

		for _, slotTime := range f.At.SlotTimes {
			if slotTime.Duration > 12*time.Second {
				return errors.New("at.slotTimes must be less than 12s")
			}
		}
	}

	return nil
}

type BeaconCommitteesConfig struct {
	Enabled bool `yaml:"enabled" default:"false"`
}

type ProposerDutyConfig struct {
	Enabled bool `yaml:"enabled" default:"true"`
}

// BeaconBlobConfig configures beacon blob metadata events derived from block's
// blob_kzg_commitments. This captures blob metadata with versioned_hash for
// joining with execution_engine_get_blobs events.
type BeaconBlobConfig struct {
	Enabled bool `yaml:"enabled" default:"false"`
}
