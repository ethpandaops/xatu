package harness

import "github.com/ethpandaops/xatu/pkg/clmimicry"

type Input struct {
	Type           string `yaml:"type" default:"tcp"`
	Address        string `yaml:"address" default:"127.0.0.1:9600"`
	Path           string `yaml:"path"`
	Workers        int    `yaml:"workers"`
	ExitAtEOF      bool   `yaml:"exitAtEof"`
	GenesisTime    int64  `yaml:"genesisTime"`
	SecondsPerSlot uint64 `yaml:"secondsPerSlot" default:"12"`
	SlotsPerEpoch  uint64 `yaml:"slotsPerEpoch" default:"32"`
	NetworkID      uint64 `yaml:"networkId"`
	CommitteesFile string `yaml:"committeesFile"`
}

type Config struct {
	clmimicry.Config `yaml:",inline"`
	Input            Input `yaml:"input"`
}
