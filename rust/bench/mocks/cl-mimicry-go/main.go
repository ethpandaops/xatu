// Command cl-mimicry-go drives the Go pkg/clmimicry processor with Hermes trace events.
//
// Usage: cl-mimicry-go cl-mimicry --config config.yaml
package main

import (
	"bufio"
	"context"
	"errors"
	"flag"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/signal"
	"runtime"
	"sync"
	"syscall"
	"time"

	"github.com/creasty/defaults"
	"github.com/ethpandaops/ethwallclock"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/google/uuid"
	"github.com/prometheus/client_golang/prometheus/promhttp"
	"github.com/sirupsen/logrus"

	"github.com/ethpandaops/xatu/pkg/clmimicry"
	"github.com/ethpandaops/xatu/pkg/configenv"
	"github.com/ethpandaops/xatu/pkg/output"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/rust/bench/mocks/cl-mimicry-go/harness"
)

var knownNetworks = map[string]struct {
	genesis int64
	id      uint64
}{
	"mainnet": {1606824023, 1},
	"sepolia": {1655733600, 11155111},
	"holesky": {1695902400, 17000},
	"hoodi":   {1742213400, 560048},
}

type mimicry struct {
	cfg        *harness.Config
	log        logrus.FieldLogger
	id         uuid.UUID
	sinks      []output.Sink
	metrics    *clmimicry.Metrics
	networkID  uint64
	clockDrift time.Duration
	duties     *staticDuties
}

func (m *mimicry) GetClientMeta(_ context.Context) (*xatu.ClientMeta, error) {
	return &xatu.ClientMeta{
		Name:           m.cfg.Name,
		Version:        xatu.Short(),
		Id:             m.id.String(),
		Implementation: xatu.Implementation,
		Os:             runtime.GOOS,
		ModuleName:     xatu.ModuleName_CL_MIMICRY,
		ClockDrift: func() uint64 {
			ms := m.clockDrift.Milliseconds()
			if ms < 0 {
				return 0
			}

			return uint64(ms)
		}(),
		Ethereum: &xatu.ClientMeta_Ethereum{
			Network: &xatu.ClientMeta_Ethereum_Network{
				Name: m.cfg.Ethereum.Network,
				Id:   m.networkID,
			},
			Execution: &xatu.ClientMeta_Ethereum_Execution{},
			Consensus: &xatu.ClientMeta_Ethereum_Consensus{},
		},
		Labels: m.cfg.Labels,
	}, nil
}

func (m *mimicry) networkStr(event *xatu.DecoratedEvent) string {
	networkStr := fmt.Sprintf("%d", event.GetMeta().GetClient().GetEthereum().GetNetwork().GetId())
	if networkStr == "" || networkStr == "0" {
		networkStr = "unknown"
	}

	return networkStr
}

func eventType(event *xatu.DecoratedEvent) string {
	t := event.GetEvent().GetName().String()
	if t == "" {
		return "unknown"
	}

	return t
}

func (m *mimicry) HandleDecoratedEvent(ctx context.Context, event *xatu.DecoratedEvent) error {
	m.metrics.AddDecoratedEvent(1, eventType(event), m.networkStr(event))

	for _, sink := range m.sinks {
		if err := sink.HandleNewDecoratedEvent(ctx, event); err != nil {
			m.log.WithError(err).WithField("sink", sink.Type()).Error("Failed to send event to sink")
		}
	}

	return nil
}

func (m *mimicry) HandleDecoratedEvents(ctx context.Context, events []*xatu.DecoratedEvent) error {
	if len(events) == 0 {
		return nil
	}

	networkStr := m.networkStr(events[0])
	for _, event := range events {
		m.metrics.AddDecoratedEvent(1, eventType(event), networkStr)
	}

	for _, sink := range m.sinks {
		if err := sink.HandleNewDecoratedEvents(ctx, events); err != nil {
			m.log.WithError(err).WithField("sink", sink.Type()).Error("Failed to send events to sink")
		}
	}

	return nil
}

func (m *mimicry) GetValidatorIndex(epoch phase0.Epoch, slot phase0.Slot, committeeIndex phase0.CommitteeIndex, position uint64) (phase0.ValidatorIndex, error) {
	return m.duties.GetValidatorIndex(epoch, slot, committeeIndex, position)
}

func loadConfig(path string) (*harness.Config, error) {
	cfg := &harness.Config{}
	if err := defaults.Set(cfg); err != nil {
		return nil, err
	}

	data, err := os.ReadFile(path)
	if err != nil {
		return nil, err
	}

	if err := configenv.Decode(data, cfg); err != nil {
		return nil, err
	}

	return cfg, nil
}

func main() {
	args := os.Args[1:]
	if len(args) > 0 && args[0] == "cl-mimicry" {
		args = args[1:]
	}

	fs := flag.NewFlagSet("cl-mimicry", flag.ExitOnError)
	configPath := fs.String("config", "cl-mimicry.yaml", "config file")
	_ = fs.Parse(args)

	if err := run(*configPath); err != nil {
		logrus.WithError(err).Fatal("cl-mimicry harness failed")
	}
}

func run(configPath string) error {
	cfg, err := loadConfig(configPath)
	if err != nil {
		return err
	}

	logger := logrus.New()

	level, err := logrus.ParseLevel(cfg.LoggingLevel)
	if err != nil {
		level = logrus.InfoLevel
	}

	logger.SetLevel(level)
	log := logger.WithField("module", "cl-mimicry")

	if err := cfg.Validate(); err != nil {
		return err
	}

	sinks, err := cfg.CreateSinks(logger)
	if err != nil {
		return err
	}

	sharder, err := clmimicry.NewUnifiedSharder(&cfg.Sharding, true)
	if err != nil {
		return fmt.Errorf("failed to create sharder: %w", err)
	}

	network := knownNetworks[cfg.Ethereum.Network]

	genesis := network.genesis
	if cfg.Input.GenesisTime != 0 {
		genesis = cfg.Input.GenesisTime
	}

	networkID := network.id
	if cfg.Input.NetworkID != 0 {
		networkID = cfg.Input.NetworkID
	}

	if genesis == 0 {
		return fmt.Errorf("unknown genesis for network %q: set input.genesisTime", cfg.Ethereum.Network)
	}

	duties := &staticDuties{}
	if cfg.Input.CommitteesFile != "" {
		if duties, err = loadDuties(cfg.Input.CommitteesFile, cfg.Input.SlotsPerEpoch); err != nil {
			return err
		}
	}

	m := &mimicry{
		cfg:       cfg,
		log:       log,
		id:        uuid.New(),
		sinks:     sinks,
		metrics:   clmimicry.NewMetrics("xatu_cl_mimicry"),
		networkID: networkID,
		duties:    duties,
	}

	go func() {
		sm := http.NewServeMux()
		sm.Handle("/metrics", promhttp.Handler())

		server := &http.Server{Addr: cfg.MetricsAddr, ReadHeaderTimeout: 15 * time.Second, Handler: sm}

		log.Infof("Serving metrics at %s", cfg.MetricsAddr)

		if err := server.ListenAndServe(); err != nil {
			log.Fatal(err)
		}
	}()

	if cfg.ProbeAddr != nil {
		go func() {
			server := &http.Server{
				Addr:              *cfg.ProbeAddr,
				ReadHeaderTimeout: 120 * time.Second,
				Handler: http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
					w.WriteHeader(http.StatusOK)
					_, _ = w.Write([]byte("OK"))
				}),
			}
			if err := server.ListenAndServe(); err != nil {
				log.Fatal(err)
			}
		}()
	}

	log.WithField("version", xatu.Full()).WithField("id", m.id.String()).Info("Starting Xatu in consensus layer mimicry mode")
	log.Info(cfg.Sharding.LogSummary())

	ctx := context.Background()

	for _, sink := range sinks {
		if err := sink.Start(ctx); err != nil {
			return err
		}
	}

	wallclock := ethwallclock.NewEthereumBeaconChain(
		time.Unix(genesis, 0),
		time.Duration(cfg.Input.SecondsPerSlot)*time.Second,
		cfg.Input.SlotsPerEpoch,
	)

	processor := clmimicry.NewProcessor(
		m,
		m,
		m.metrics,
		m,
		sharder,
		clmimicry.NewEventCategorizer(),
		wallclock,
		m.clockDrift,
		cfg.Events,
		log.WithField("component", "processor"),
	)

	lines := make(chan []byte, 8192)

	done, err := startInput(&cfg.Input, lines, log)
	if err != nil {
		return err
	}

	workers := cfg.Input.Workers
	if workers <= 0 {
		workers = runtime.NumCPU()
	}

	var wg sync.WaitGroup

	for range workers {
		wg.Add(1)

		go func() {
			defer wg.Done()

			for line := range lines {
				event, err := decodeEvent(line)
				if err != nil {
					log.WithError(err).Error("Failed to decode hermes event")

					continue
				}

				if err := processor.HandleHermesEvent(ctx, event); err != nil {
					log.WithError(err).Error("Failed to handle hermes event")
				}
			}
		}()
	}

	finished := make(chan struct{})

	go func() {
		<-done
		wg.Wait()
		close(finished)
	}()

	cancel := make(chan os.Signal, 1)
	signal.Notify(cancel, syscall.SIGTERM, syscall.SIGINT)

	exitAtEOF := cfg.Input.ExitAtEOF && cfg.Input.Type == "file"

	if exitAtEOF {
		select {
		case sig := <-cancel:
			log.Printf("Caught signal: %v", sig)
		case <-finished:
			log.Info("Input exhausted")
		}
	} else {
		sig := <-cancel
		log.Printf("Caught signal: %v", sig)
	}

	log.Printf("Flushing sinks")

	for _, sink := range sinks {
		if err := sink.Stop(ctx); err != nil {
			return err
		}
	}

	return nil
}

func pump(r io.Reader, lines chan<- []byte) error {
	scanner := bufio.NewScanner(r)
	scanner.Buffer(make([]byte, 1<<20), 64<<20)

	for scanner.Scan() {
		b := scanner.Bytes()
		if len(b) == 0 {
			continue
		}

		line := make([]byte, len(b))
		copy(line, b)
		lines <- line
	}

	return scanner.Err()
}

func startInput(cfg *harness.Input, lines chan []byte, log logrus.FieldLogger) (<-chan struct{}, error) {
	done := make(chan struct{})

	switch cfg.Type {
	case "file":
		f, err := os.Open(cfg.Path)
		if err != nil {
			return nil, fmt.Errorf("opening input %s: %w", cfg.Path, err)
		}

		go func() {
			defer f.Close()

			if err := pump(f, lines); err != nil {
				log.WithError(err).Error("input file read failed")
			}

			close(lines)
			close(done)
		}()
	case "tcp":
		listener, err := net.Listen("tcp", cfg.Address)
		if err != nil {
			return nil, fmt.Errorf("binding input listener %s: %w", cfg.Address, err)
		}

		log.WithField("address", cfg.Address).Info("Listening for Hermes trace events")

		go func() {
			for {
				conn, err := listener.Accept()
				if err != nil {
					if errors.Is(err, net.ErrClosed) {
						return
					}

					log.WithError(err).Warn("accept failed")

					continue
				}

				log.WithField("peer", conn.RemoteAddr().String()).Info("Trace event stream connected")

				go func() {
					defer conn.Close()

					if err := pump(conn, lines); err != nil {
						log.WithError(err).Warn("trace event stream failed")
					}

					log.WithField("peer", conn.RemoteAddr().String()).Info("Trace event stream closed")
				}()
			}
		}()
	default:
		return nil, fmt.Errorf("unknown input type %q (expected tcp or file)", cfg.Type)
	}

	return done, nil
}
