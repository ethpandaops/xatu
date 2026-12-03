package main

import (
	"fmt"
	"os"
	"reflect"

	"github.com/ethpandaops/go-eth2-client/spec/phase0"

	"github.com/ethpandaops/xatu/pkg/cannon"
	"github.com/ethpandaops/xatu/pkg/consumoor"
	"github.com/ethpandaops/xatu/pkg/discovery"
	discoveryP2P "github.com/ethpandaops/xatu/pkg/discovery/p2p"
	discoveryStatic "github.com/ethpandaops/xatu/pkg/discovery/p2p/static"
	discoveryXatu "github.com/ethpandaops/xatu/pkg/discovery/p2p/xatu"
	"github.com/ethpandaops/xatu/pkg/mimicry"
	mimicryCoordinator "github.com/ethpandaops/xatu/pkg/mimicry/coordinator"
	mimicryStatic "github.com/ethpandaops/xatu/pkg/mimicry/coordinator/static"
	mimicryXatu "github.com/ethpandaops/xatu/pkg/mimicry/coordinator/xatu/coordinator"
	"github.com/ethpandaops/xatu/pkg/relaymonitor"
	"github.com/ethpandaops/xatu/pkg/run"
	"github.com/ethpandaops/xatu/pkg/server"
	"github.com/ethpandaops/xatu/pkg/server/geoip"
	"github.com/ethpandaops/xatu/pkg/server/geoip/maxmind"
	"github.com/ethpandaops/xatu/pkg/server/store"
	"github.com/ethpandaops/xatu/pkg/server/store/memory"
	redisCluster "github.com/ethpandaops/xatu/pkg/server/store/redis/cluster"
	redisServer "github.com/ethpandaops/xatu/pkg/server/store/redis/server"
	"github.com/ethpandaops/xatu/rust/bench/parity/goconfig/walk"
)

func load(component, file string) (any, error) {
	switch component {
	case "server":
		walk.Resolvers[reflect.TypeOf(store.Config{})] = resolveServerStore
		walk.Resolvers[reflect.TypeOf(geoip.Config{})] = resolveServerGeoIP

		type plain server.Config

		return walk.DecodeInto(file, &plain{}, false, false)
	case "sentry":
		return loadSentry(file)
	case "cannon":
		type plain cannon.Config

		conf, err := walk.DecodeInto(file, &plain{}, false, false)
		if err != nil {
			return nil, err
		}

		effective, err := walk.Walk(reflect.ValueOf(conf))
		if err != nil {
			return nil, err
		}

		// phase0.Epoch marshals to a JSON string, which the YAML decoder rejects.
		return epochsAsNumbers(effective), nil
	case "mimicry":
		type plain mimicry.Config

		walk.Resolvers[reflect.TypeOf(mimicryCoordinator.Config{})] = resolveMimicryCoordinator

		return walk.DecodeInto(file, &plain{}, false, false)
	case "discovery":
		type plain discovery.Config

		walk.Resolvers[reflect.TypeOf(discoveryP2P.Config{})] = resolveDiscoveryP2P

		return walk.DecodeInto(file, &plain{}, false, false)
	case "relay-monitor":
		type plain relaymonitor.Config

		return walk.DecodeInto(file, &plain{}, false, true)
	case "consumoor":
		type plain consumoor.Config

		return walk.DecodeInto(file, &plain{}, true, false)
	case "run":
		type plain run.Config

		return walk.DecodeInto(file, &plain{}, false, false)
	default:
		return nil, fmt.Errorf("unknown component %q", component)
	}
}

func resolveServerStore(parent reflect.Value, raw walk.Unmarshaler) (any, error) {
	switch parent.Interface().(store.Config).Type {
	case store.TypeMemory:
		return &memory.Config{}, nil
	case store.TypeRedisServer:
		return walk.Typed(raw, &redisServer.Config{})
	case store.TypeRedisCluster:
		return walk.Typed(raw, &redisCluster.Config{})
	default:
		return walk.Generic(raw)
	}
}

func resolveServerGeoIP(parent reflect.Value, raw walk.Unmarshaler) (any, error) {
	if parent.Interface().(geoip.Config).Type == geoip.TypeMaxmind {
		return walk.Typed(raw, &maxmind.Config{})
	}

	return walk.Generic(raw)
}

func resolveMimicryCoordinator(parent reflect.Value, raw walk.Unmarshaler) (any, error) {
	c, ok := parent.Interface().(mimicryCoordinator.Config)
	if !ok {
		return nil, fmt.Errorf("unexpected parent %s", parent.Type())
	}

	switch c.Type {
	case mimicryCoordinator.TypeStatic:
		return walk.Typed(raw, &mimicryStatic.Config{})
	case mimicryCoordinator.TypeXatu:
		return walk.Typed(raw, &mimicryXatu.Config{})
	default:
		return walk.Generic(raw)
	}
}

func resolveDiscoveryP2P(parent reflect.Value, raw walk.Unmarshaler) (any, error) {
	c, ok := parent.Interface().(discoveryP2P.Config)
	if !ok {
		return nil, fmt.Errorf("unexpected parent %s", parent.Type())
	}

	switch c.Type {
	case discoveryP2P.TypeStatic:
		return walk.Typed(raw, &discoveryStatic.Config{})
	case discoveryP2P.TypeXatu:
		return walk.Typed(raw, &discoveryXatu.Config{})
	default:
		return walk.Generic(raw)
	}
}

func epochsAsNumbers(v any) any {
	switch t := v.(type) {
	case phase0.Epoch:
		return uint64(t)
	case map[string]any:
		for k, x := range t {
			t[k] = epochsAsNumbers(x)
		}
	case []any:
		for i, x := range t {
			t[i] = epochsAsNumbers(x)
		}
	}

	return v
}

func main() {
	if len(os.Args) != 3 {
		fmt.Fprintln(os.Stderr, "usage: goconfig <component> <config.yaml>")
		os.Exit(2)
	}

	conf, err := load(os.Args[1], os.Args[2])
	if err == nil {
		err = walk.Print(conf)
	}

	if err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
