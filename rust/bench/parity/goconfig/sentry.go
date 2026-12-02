package main

import (
	"fmt"
	"os"

	"gopkg.in/yaml.v3"

	"github.com/ethpandaops/xatu/pkg/sentry"
)

func loadSentry(file string) (any, error) {
	data, err := os.ReadFile(file)
	if err != nil {
		return nil, err
	}

	conf, err := sentry.ParseConfig(data)
	if err != nil {
		return nil, err
	}

	if conf.Preset == "" {
		return conf, nil
	}

	preset, err := sentry.GetPreset(conf.Preset)
	if err != nil {
		return nil, fmt.Errorf("failed to get preset: %w", err)
	}

	if err := yaml.Unmarshal(preset.Value, conf); err != nil {
		return nil, fmt.Errorf("failed to merge config and preset: %w", err)
	}

	return conf, nil
}
