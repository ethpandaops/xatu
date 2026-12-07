package output

import (
	"errors"
	"fmt"

	"github.com/ethpandaops/xatu/v2/pkg/internal/configdecode"
	"github.com/ethpandaops/xatu/v2/pkg/observability"
	"github.com/ethpandaops/xatu/v2/pkg/output/http"
	"github.com/ethpandaops/xatu/v2/pkg/output/stdout"
	"github.com/ethpandaops/xatu/v2/pkg/output/xatu"
	"github.com/ethpandaops/xatu/v2/pkg/processor"
	pxatu "github.com/ethpandaops/xatu/v2/pkg/proto/xatu"
)

type Config struct {
	Name     string   `yaml:"name"`
	SinkType SinkType `yaml:"type"`

	Config *RawMessage `yaml:"config"`

	FilterConfig pxatu.EventFilterConfig `yaml:"filter"`

	ShippingMethod *processor.ShippingMethod `yaml:"shippingMethod"`
}

func (c *Config) Validate() error {
	if c.SinkType == SinkTypeUnknown {
		return errors.New("sink type is required")
	}

	return nil
}

func NewSink(name string, sinkType SinkType, config *RawMessage, log observability.ContextualLogger, filterConfig *pxatu.EventFilterConfig, shippingMethod processor.ShippingMethod) (Sink, error) {
	if sinkType == SinkTypeUnknown {
		return nil, errors.New("sink type is required")
	}

	switch sinkType {
	case SinkTypeHTTP:
		conf := &http.Config{}

		if err := configdecode.Decode(config, conf); err != nil {
			return nil, err
		}

		return http.New(name, conf, log, filterConfig, shippingMethod)
	case SinkTypeStdOut:
		conf := &stdout.Config{}

		if err := configdecode.Decode(config, conf); err != nil {
			return nil, err
		}

		return stdout.New(name, conf, log, filterConfig, shippingMethod)
	case SinkTypeXatu:
		conf := &xatu.Config{}

		if err := configdecode.Decode(config, conf); err != nil {
			return nil, err
		}

		return xatu.New(name, conf, log, filterConfig, shippingMethod)
	default:
		return nil, fmt.Errorf("sink type %s is unknown", sinkType)
	}
}
