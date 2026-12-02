package sentry

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"slices"

	//nolint:gosec // only exposed if pprofAddr config is set
	_ "net/http/pprof"
	"os"
	"os/signal"
	"runtime"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/beevik/ntp"
	"github.com/ethpandaops/beacon/pkg/beacon"
	eth2v1 "github.com/ethpandaops/go-eth2-client/api/v1"
	"github.com/ethpandaops/go-eth2-client/spec"
	"github.com/ethpandaops/go-eth2-client/spec/altair"
	"github.com/ethpandaops/go-eth2-client/spec/electra"
	"github.com/ethpandaops/go-eth2-client/spec/gloas"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/go-co-op/gocron/v2"
	"github.com/google/uuid"
	"github.com/prometheus/client_golang/prometheus/promhttp"
	"google.golang.org/protobuf/types/known/wrapperspb"
	"gopkg.in/yaml.v3"

	"github.com/ethpandaops/xatu/pkg/networks"
	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/output"
	oxatu "github.com/ethpandaops/xatu/pkg/output/xatu"
	xatuethv1 "github.com/ethpandaops/xatu/pkg/proto/eth/v1"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/cache"
	"github.com/ethpandaops/xatu/pkg/sentry/ethereum"
	v1 "github.com/ethpandaops/xatu/pkg/sentry/event/beacon/eth/v1"
	v2 "github.com/ethpandaops/xatu/pkg/sentry/event/beacon/eth/v2"
	"github.com/ethpandaops/xatu/pkg/sentry/execution"
)

const unknown = "unknown"

type Sentry struct {
	Config *Config

	sinks []output.Sink

	// sinkSuppress is parallel to sinks and rate-limits per-sink send failure logs.
	sinkSuppress []observability.Suppressor

	beacon *ethereum.BeaconNode

	// execution is the client the execution watchers share; executionMu guards it, executionStops and executionStopped.
	execution        *execution.Client
	executionMu      sync.Mutex
	executionStops   []func() error
	executionStopped bool
	stateSizeWatcher atomic.Pointer[execution.StateSizeWatcher]

	// clockDrift stores the current correction in nanoseconds. Event callbacks load it
	// once and reuse that snapshot for timestamps and metadata.
	clockDrift atomic.Int64

	log observability.ContextualLogger

	duplicateCache *cache.DuplicateCache

	id uuid.UUID

	metrics *Metrics

	scheduler gocron.Scheduler

	latestForkChoice   *v1.ForkChoice
	latestForkChoiceMu sync.RWMutex

	// forkChoiceV2RetryAt is when to next try the v2 fork choice endpoint, in
	// unix nanoseconds, after the beacon node showed it cannot serve v2 (no
	// endpoint, or a response that does not follow the spec).
	forkChoiceV2RetryAt atomic.Int64

	preset *Preset

	// shutdownMu guards shutdownFuncs and shuttingDown, since hooks are added from the beacon-ready callback.
	shutdownMu    sync.Mutex
	shutdownFuncs []func(context.Context) error
	shuttingDown  bool

	summary *Summary
}

func New(ctx context.Context, log observability.ContextualLogger, config *Config, overrides *Override) (*Sentry, error) {
	log = log.WithField("module", "sentry")

	if config == nil {
		return nil, errors.New("config is required")
	}

	var preset *Preset

	// Merge preset if its set
	if overrides.Preset.Enabled || config.Preset != "" {
		var presetName string

		if overrides.Preset.Enabled {
			presetName = overrides.Preset.Value
		} else {
			presetName = config.Preset
		}

		p, err := GetPreset(presetName)
		if err != nil {
			return nil, fmt.Errorf("failed to get preset: %w", err)
		}

		preset = p

		log.WithField("preset", presetName).WithContext(ctx).Info("Applying preset")

		// Merge the 2 yaml files
		if err := yaml.Unmarshal(preset.Value, config); err != nil {
			return nil, fmt.Errorf("failed to merge config and preset: %w", err)
		}
	}

	// If the beacon node override is set, use it
	if overrides.BeaconNodeURL.Enabled {
		log.WithContext(ctx).Info("Overriding beacon node URL")

		config.Ethereum.BeaconNodeAddress = overrides.BeaconNodeURL.Value
	}

	// If the metrics address override is set, use it
	if overrides.MetricsAddr.Enabled {
		log.WithField("address", overrides.MetricsAddr.Value).WithContext(ctx).Info("Overriding metrics address")

		config.MetricsAddr = overrides.MetricsAddr.Value
	}

	if err := config.defaultNilSubConfigs(); err != nil {
		return nil, fmt.Errorf("failed to default config: %w", err)
	}

	if err := config.Validate(); err != nil {
		return nil, err
	}

	sinks, err := config.CreateSinks(log)
	if err != nil {
		return nil, err
	}

	beaconOpts := ethereum.Options{}

	hasAttestationSubscription := false

	attestationTopic := "attestation"

	if config.Ethereum.BeaconSubscriptions != nil {
		if slices.Contains(*config.Ethereum.BeaconSubscriptions, attestationTopic) {
			hasAttestationSubscription = true
		}
	} else if beacon.DefaultEnabledBeaconSubscriptionOptions().Enabled {
		// If no subscriptions have been provided in config, we need to check if the default options have it enabled
		if slices.Contains(beacon.DefaultEnabledBeaconSubscriptionOptions().Topics, attestationTopic) {
			hasAttestationSubscription = true
		}
	}

	if hasAttestationSubscription {
		log.WithContext(ctx).Info("Enabling beacon committees as we are subscribed to attestation events")

		beaconOpts.WithFetchBeaconCommittees(true)
	}

	if config.BeaconCommittees != nil && config.BeaconCommittees.Enabled {
		log.WithContext(ctx).Info("Enabling beacon committees as we need to fetch them on interval")
		beaconOpts.WithFetchBeaconCommittees(true)
	}

	if config.ProposerDuty != nil && config.ProposerDuty.Enabled {
		log.WithContext(ctx).Info("Enabling proposer duties as we need to fetch them on interval")
		beaconOpts.WithFetchProposerDuties(true)
	}

	b, err := ethereum.NewBeaconNode(ctx, config.Name, &config.Ethereum, log, &beaconOpts)
	if err != nil {
		return nil, err
	}

	duplicateCache := cache.NewDuplicateCache()
	duplicateCache.Start()

	scheduler, err := gocron.NewScheduler(gocron.WithLocation(time.Local))
	if err != nil {
		return nil, err
	}

	s := &Sentry{
		Config:             config,
		sinks:              sinks,
		sinkSuppress:       observability.NewSuppressors(len(sinks), 10*time.Second),
		beacon:             b,
		execution:          nil,
		log:                log,
		duplicateCache:     duplicateCache,
		id:                 uuid.New(),
		metrics:            NewMetrics("xatu_sentry"),
		scheduler:          scheduler,
		latestForkChoice:   nil,
		latestForkChoiceMu: sync.RWMutex{},
		shutdownFuncs:      []func(context.Context) error{},
		preset:             preset,
		summary:            NewSummary(log, time.Duration(60)*time.Second, b),
	}

	// If the output authorization override is set, use it
	if overrides.XatuOutputAuth.Enabled {
		log.WithContext(ctx).Info("Overriding output authorization")

		for _, sink := range s.sinks {
			if sink.Type() == string(output.SinkTypeXatu) {
				xatuSink, ok := sink.(*oxatu.Xatu)
				if !ok {
					return nil, errors.New("failed to assert xatu sink")
				}

				xatuSink.SetAuthorization(overrides.XatuOutputAuth.Value)
			}
		}
	}

	return s, nil
}

//nolint:gocyclo // Needs refactoring
func (s *Sentry) Start(ctx context.Context) error {
	if err := s.ServeMetrics(ctx); err != nil {
		return err
	}

	if s.Config.PProfAddr != nil {
		if err := s.ServePProf(ctx); err != nil {
			return err
		}
	}

	s.log.
		WithField("version", xatu.Full()).
		WithField("id", s.id.String()).WithContext(ctx).
		Info("Starting Xatu in sentry mode")

	if err := s.startBeaconCommitteesWatcher(ctx); err != nil {
		return err
	}

	if err := s.startProposerDutyWatcher(ctx); err != nil {
		return err
	}

	s.beacon.Node().OnEvent(ctx, func(ctx context.Context, event *eth2v1.Event) error {
		s.summary.AddEventStreamEvents(event.Topic, 1)

		return nil
	})

	s.beacon.OnReady(ctx, func(ctx context.Context) error {
		s.log.WithContext(ctx).Info("Internal beacon node is ready, subscribing to events")

		if s.beacon.Metadata().Network.Name == networks.NetworkNameUnknown {
			s.log.WithContext(ctx).Fatal("Unable to determine Ethereum network. Provide an override network name via ethereum.overrideNetworkName")
		}

		s.beacon.Node().OnSingleAttestation(ctx, func(ctx context.Context, ev *electra.SingleAttestation) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event, err := v1.NewEventsSingleAttestation(s.log, ev, now, s.beacon, s.duplicateCache.BeaconETHV1EventsAttestation, meta)
			if err != nil {
				return err
			}

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnAttestation(ctx, func(ctx context.Context, ev *spec.VersionedAttestation) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event, err := v1.NewEventsAttestation(s.log, ev, now, s.beacon, s.duplicateCache.BeaconETHV1EventsAttestation, meta)
			if err != nil {
				return err
			}

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnBlock(ctx, func(ctx context.Context, block *eth2v1.BlockEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsBlock(s.log, block, now, s.beacon, s.duplicateCache.BeaconETHV1EventsBlock, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			err = s.handleNewDecoratedEvent(ctx, decoratedEvent)
			if err != nil {
				return err
			}

			go func() {
				// some clients require a small delay before being able to fetch the block
				time.Sleep(1 * time.Second)

				blockRoot := xatuethv1.RootAsString(block.Block)

				beaconBlock, err := s.beacon.Node().FetchBlock(ctx, blockRoot)
				if err != nil {
					s.log.WithError(err).WithContext(ctx).Error("Failed to fetch block")
				} else {
					beaconBlockMeta, err := s.createNewClientMeta(ctx, drift)
					if err != nil {
						s.log.WithError(err).WithContext(ctx).Error("Failed to create client meta")

						return
					}

					event := v2.NewBeaconBlock(s.log, blockRoot, beaconBlock, now, s.beacon, s.duplicateCache.BeaconETHV2BeaconBlock, beaconBlockMeta)

					ignore, err := event.ShouldIgnore(ctx)
					if err != nil {
						s.log.
							WithError(err).
							WithField("event", xatu.Event_BEACON_API_ETH_V2_BEACON_BLOCK).WithContext(ctx).
							Error("Failed to check if event should be ignored")

						return
					}

					if ignore {
						return
					}

					decoratedEvent, err := event.Decorate(ctx)
					if err != nil {
						s.log.WithError(err).WithContext(ctx).Error("Failed to decorate event")

						return
					}

					if err := s.handleNewDecoratedEvent(ctx, decoratedEvent); err != nil {
						s.log.WithError(err).WithContext(ctx).Error("Failed to handle new decorated event")

						return
					}
				}
			}()

			return nil
		})

		s.beacon.Node().OnBlockGossip(ctx, func(ctx context.Context, block *eth2v1.BlockGossipEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsBlockGossip(s.log, block, now, s.beacon, s.duplicateCache.BeaconETHV1EventsBlockGossip, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnChainReOrg(ctx, func(ctx context.Context, chainReorg *eth2v1.ChainReorgEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsChainReorg(s.log, chainReorg, now, s.beacon, s.duplicateCache.BeaconETHV1EventsChainReorg, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnHead(ctx, func(ctx context.Context, head *eth2v1.HeadEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsHead(s.log, head, now, s.beacon, s.duplicateCache.BeaconETHV1EventsHead, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			if err := s.handleNewDecoratedEvent(ctx, decoratedEvent); err != nil {
				return err
			}

			// Trigger state size polling if enabled in "head" mode.
			if err := s.onHeadEventForStateSize(ctx); err != nil {
				s.log.WithError(err).WithContext(ctx).Debug("Failed to trigger state size polling on head event")
			}

			return nil
		})

		s.beacon.Node().OnHeadV2(ctx, func(ctx context.Context, head *eth2v1.HeadEventV2) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsHeadV3(s.log, head, now, s.beacon, s.duplicateCache.BeaconETHV1EventsHeadV3, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			if err := s.handleNewDecoratedEvent(ctx, decoratedEvent); err != nil {
				return err
			}

			// Trigger state size polling if enabled in "head" mode.
			if err := s.onHeadEventForStateSize(ctx); err != nil {
				s.log.WithError(err).WithContext(ctx).Debug("Failed to trigger state size polling on head_v2 event")
			}

			return nil
		})

		s.beacon.Node().OnVoluntaryExit(ctx, func(ctx context.Context, voluntaryExit *phase0.SignedVoluntaryExit) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsVoluntaryExit(s.log, voluntaryExit, now, s.beacon, s.duplicateCache.BeaconETHV1EventsVoluntaryExit, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnContributionAndProof(ctx, func(ctx context.Context, contributionAndProof *altair.SignedContributionAndProof) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsContributionAndProof(s.log, contributionAndProof, now, s.beacon, s.duplicateCache.BeaconETHV1EventsContributionAndProof, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnFinalizedCheckpoint(ctx, func(ctx context.Context, finalizedCheckpoint *eth2v1.FinalizedCheckpointEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsFinalizedCheckpoint(s.log, finalizedCheckpoint, now, s.beacon, s.duplicateCache.BeaconETHV1EventsFinalizedCheckpoint, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnBlobSidecar(ctx, func(ctx context.Context, blobSidecar *eth2v1.BlobSidecarEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsBlobSidecar(s.log, blobSidecar, now, s.beacon, s.duplicateCache.BeaconEthV1EventsBlobSidecar, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnDataColumnSidecar(ctx, func(ctx context.Context, dataColumnSidecar *eth2v1.DataColumnSidecarEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsDataColumnSidecar(s.log, dataColumnSidecar, now, s.beacon, s.duplicateCache.BeaconEthV1EventsDataColumnSidecar, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		// EIP-7732 ePBS SSE handlers. The connected beacon node only emits
		// these on Gloas+ networks; pre-Gloas the broker simply receives no
		// events on these topics so the handlers are no-ops.
		s.beacon.Node().OnExecutionPayload(ctx, func(ctx context.Context, ev *eth2v1.ExecutionPayloadEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsExecutionPayload(s.log, ev, now, s.beacon, s.duplicateCache.BeaconETHV1EventsExecutionPayload, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnExecutionPayloadGossip(ctx, func(ctx context.Context, ev *eth2v1.ExecutionPayloadEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsExecutionPayloadGossip(s.log, ev, now, s.beacon, s.duplicateCache.BeaconETHV1EventsExecutionPayloadGossip, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnExecutionPayloadAvailable(ctx, func(ctx context.Context, ev *eth2v1.ExecutionPayloadAvailableEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsExecutionPayloadAvailable(s.log, ev, now, s.beacon, s.duplicateCache.BeaconETHV1EventsExecutionPayloadAvailable, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnExecutionPayloadBid(ctx, func(ctx context.Context, bid *gloas.SignedExecutionPayloadBid) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsExecutionPayloadBid(s.log, bid, now, s.beacon, s.duplicateCache.BeaconETHV1EventsExecutionPayloadBid, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnPayloadAttestationMessage(ctx, func(ctx context.Context, msg *gloas.PayloadAttestationMessage) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsPayloadAttestation(s.log, msg, now, s.beacon, s.duplicateCache.BeaconETHV1EventsPayloadAttestationMessage, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnProposerPreferences(ctx, func(ctx context.Context, prefs *gloas.SignedProposerPreferences) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsProposerPreferences(s.log, prefs, now, s.beacon, s.duplicateCache.BeaconETHV1EventsProposerPreferences, meta)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		s.beacon.Node().OnFastConfirmation(ctx, func(ctx context.Context, ev *eth2v1.FastConfirmationEvent) error {
			drift := time.Duration(s.clockDrift.Load())
			now := time.Now().Add(drift)

			meta, err := s.createNewClientMeta(ctx, drift)
			if err != nil {
				return err
			}

			event := v1.NewEventsFastConfirmation(
				s.log,
				newFastConfirmationData(ev),
				now,
				s.beacon,
				s.duplicateCache.BeaconETHV1EventsFastConfirmation,
				meta,
			)

			ignore, err := event.ShouldIgnore(ctx)
			if err != nil {
				return err
			}

			if ignore {
				return nil
			}

			decoratedEvent, err := event.Decorate(ctx)
			if err != nil {
				return err
			}

			return s.handleNewDecoratedEvent(ctx, decoratedEvent)
		})

		// Beacon blob metadata emission on block receipt
		if s.Config.BeaconBlob != nil && s.Config.BeaconBlob.Enabled {
			s.log.WithContext(ctx).Info("Beacon blob metadata emission enabled")

			s.beacon.Node().OnBlock(ctx, func(ctx context.Context, block *eth2v1.BlockEvent) error {
				// Small delay to ensure block is available for fetching
				time.Sleep(1 * time.Second)

				blockRoot := xatuethv1.RootAsString(block.Block)
				s.fetchAndEmitBeaconBlobs(ctx, blockRoot, block.Slot)

				return nil
			})
		}

		if err := s.startForkChoiceSchedule(ctx); err != nil {
			return err
		}

		if err := s.startAttestationDataSchedule(ctx); err != nil {
			return err
		}

		if err := s.startValidatorBlockSchedule(ctx); err != nil {
			return err
		}

		// An unreachable execution node never stops the sentry; each watcher retries until it starts.
		s.startExecutionWatchers(ctx)

		return nil
	})

	if err := s.startCrons(ctx); err != nil {
		s.log.WithError(err).WithContext(ctx).Fatal("Failed to start crons")
	}

	for _, sink := range s.sinks {
		s.log.WithField("type", sink.Type()).WithField("name", sink.Name()).WithContext(ctx).Info("Starting sink")

		if err := sink.Start(ctx); err != nil {
			return err
		}
	}

	if err := s.startOTLPReceiver(ctx); err != nil {
		return err
	}

	go s.summary.Start(ctx)

	if s.Config.Ethereum.OverrideNetworkName != "" {
		s.log.WithField("network", s.Config.Ethereum.OverrideNetworkName).WithContext(ctx).Info("Overriding network name")
	}

	signals := make(chan os.Signal, 1)
	signal.Notify(signals, syscall.SIGTERM, syscall.SIGINT)

	// The beacon node runs until it fails, so watch the signal alongside it; cancelling it stops the event handlers.
	beaconCtx, stopBeacon := context.WithCancel(ctx)
	defer stopBeacon()

	beaconErr := make(chan error, 1)

	go func() {
		beaconErr <- s.beacon.Start(beaconCtx)
	}()

	select {
	case err := <-beaconErr:
		return err
	case sig := <-signals:
		s.log.WithContext(ctx).Printf("Caught signal: %v", sig)
	}

	stopBeacon()

	return s.shutdown(ctx)
}

// shutdownTimeout bounds shutdown below the 300s terminationGracePeriodSeconds sentry pods run with.
const shutdownTimeout = 4 * time.Minute

// shutdown stops the producers, runs the hooks and flushes the sinks, logging failures so one cannot skip the rest.
func (s *Sentry) shutdown(ctx context.Context) error {
	ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), shutdownTimeout)
	defer cancel()

	var errs []error

	if err := s.beacon.Node().Stop(ctx); err != nil {
		errs = append(errs, fmt.Errorf("beacon node: %w", err))
	}

	if err := s.scheduler.Shutdown(); err != nil {
		errs = append(errs, fmt.Errorf("scheduler: %w", err))
	}

	for _, f := range s.takeShutdownFuncs() {
		if err := f(ctx); err != nil {
			errs = append(errs, err)
		}
	}

	s.log.WithContext(ctx).Printf("Flushing sinks")

	for _, sink := range s.sinks {
		if err := sink.Stop(ctx); err != nil {
			errs = append(errs, fmt.Errorf("sink %s: %w", sink.Name(), err))
		}
	}

	for _, err := range errs {
		s.log.WithError(err).WithContext(ctx).Error("Shutdown step failed")
	}

	return errors.Join(errs...)
}

// addShutdownFunc registers f to run on shutdown, and reports false once shutdown has begun.
func (s *Sentry) addShutdownFunc(f func(context.Context) error) bool {
	s.shutdownMu.Lock()
	defer s.shutdownMu.Unlock()

	if s.shuttingDown {
		return false
	}

	s.shutdownFuncs = append(s.shutdownFuncs, f)

	return true
}

// takeShutdownFuncs marks shutdown as begun and returns the registered hooks.
func (s *Sentry) takeShutdownFuncs() []func(context.Context) error {
	s.shutdownMu.Lock()
	defer s.shutdownMu.Unlock()

	s.shuttingDown = true

	return s.shutdownFuncs
}

func (s *Sentry) ServeMetrics(ctx context.Context) error {
	if s.Config.MetricsAddr == "" {
		return nil
	}

	go func() {
		sm := http.NewServeMux()
		sm.Handle("/metrics", promhttp.Handler())

		server := &http.Server{
			Addr:              s.Config.MetricsAddr,
			ReadHeaderTimeout: 15 * time.Second,
			Handler:           sm,
		}

		s.log.WithContext(ctx).Infof("Serving metrics at %s", s.Config.MetricsAddr)

		if err := server.ListenAndServe(); err != nil {
			s.log.WithContext(ctx).Fatal(err)
		}
	}()

	return nil
}

func (s *Sentry) ServePProf(ctx context.Context) error {
	pprofServer := &http.Server{
		Addr:              *s.Config.PProfAddr,
		ReadHeaderTimeout: 120 * time.Second,
	}

	go func() {
		s.log.WithContext(ctx).Infof("Serving pprof at %s", *s.Config.PProfAddr)

		if err := pprofServer.ListenAndServe(); err != nil {
			s.log.WithContext(ctx).Fatal(err)
		}
	}()

	return nil
}

func (s *Sentry) createNewClientMeta(ctx context.Context, clockDrift time.Duration) (*xatu.ClientMeta, error) {
	var networkMeta *xatu.ClientMeta_Ethereum_Network

	network := s.beacon.Metadata().Network
	if network != nil {
		networkMeta = &xatu.ClientMeta_Ethereum_Network{
			Name: string(network.Name),
			Id:   network.ID,
		}

		if s.Config.Ethereum.OverrideNetworkName != "" {
			networkMeta.Name = s.Config.Ethereum.OverrideNetworkName
		}
	}

	clientName := s.Config.Name
	if clientName == "" {
		hashed, err := s.beacon.Metadata().NodeIDHash()
		if err != nil {
			return nil, err
		}

		clientName = hashed
	}

	presetName := ""
	if s.preset != nil {
		presetName = s.preset.Name
	}

	return &xatu.ClientMeta{
		Name:           clientName,
		Version:        xatu.Short(),
		Id:             s.id.String(),
		Implementation: xatu.Implementation,
		ModuleName:     xatu.ModuleName_SENTRY,
		Os:             runtime.GOOS,
		ClockDrift:     uint64(clockDrift.Milliseconds()), //nolint:gosec // Preserve the legacy unsigned encoding; ClockDriftMs carries the signed correction.
		ClockDriftMs:   wrapperspb.Int64(clockDrift.Milliseconds()),
		Ethereum: &xatu.ClientMeta_Ethereum{
			Network:   networkMeta,
			Execution: &xatu.ClientMeta_Ethereum_Execution{},
			Consensus: &xatu.ClientMeta_Ethereum_Consensus{
				Implementation: s.beacon.Metadata().Client(ctx),
				Version:        s.beacon.Metadata().NodeVersion(ctx),
			},
		},
		Labels:     s.Config.Labels,
		PresetName: presetName,
	}, nil
}

func (s *Sentry) startCrons(ctx context.Context) error {
	if _, err := s.scheduler.NewJob(
		gocron.DurationJob(5*time.Minute),
		gocron.NewTask(
			func(ctx context.Context) {
				if err := s.syncClockDrift(ctx); err != nil {
					s.log.WithError(err).WithContext(ctx).Error("Failed to sync clock drift")
				}
			},
			ctx,
		),
		gocron.WithStartAt(gocron.WithStartImmediately()),
	); err != nil {
		return err
	}

	s.scheduler.Start()

	return nil
}

func (s *Sentry) syncClockDrift(_ context.Context) error {
	response, err := ntp.Query(s.Config.NTPServer)
	if err != nil {
		return err
	}

	err = response.Validate()
	if err != nil {
		return err
	}

	drift := response.ClockOffset.Round(time.Millisecond)
	s.clockDrift.Store(int64(drift))

	s.log.WithField("drift", drift).Debug("Updated clock drift")

	if drift > 2*time.Second || drift < -2*time.Second {
		s.log.WithField("drift", drift).Warn("Large clock drift detected, consider configuring an NTP server on your instance")
	}

	return err
}

func (s *Sentry) handleNewDecoratedEvent(ctx context.Context, event *xatu.DecoratedEvent) error {
	if err := s.beacon.Synced(ctx); err != nil {
		return err
	}

	return s.sendDecoratedEvent(ctx, event)
}

func (s *Sentry) sendDecoratedEvent(ctx context.Context, event *xatu.DecoratedEvent) error {
	s.recordDecoratedEvent(event)

	for i, sink := range s.sinks {
		if err := sink.HandleNewDecoratedEvent(ctx, event); err != nil {
			s.logSinkError(ctx, i, event, err)
		}
	}

	return nil
}

func (s *Sentry) recordDecoratedEvent(event *xatu.DecoratedEvent) {
	network := event.GetMeta().GetClient().GetEthereum().GetNetwork().GetId()
	networkStr := fmt.Sprintf("%d", network)

	if networkStr == "" || networkStr == "0" {
		networkStr = unknown
	}

	eventType := event.GetEvent().GetName().String()
	if eventType == "" {
		eventType = unknown
	}

	s.metrics.AddDecoratedEvent(1, eventType, networkStr)

	s.summary.AddEventsExported(1)
}

func (s *Sentry) logSinkError(ctx context.Context, i int, event *xatu.DecoratedEvent, err error) {
	ok, suppressed := s.sinkSuppress[i].Allow(time.Now())
	if !ok {
		return
	}

	s.log.
		WithError(err).
		WithField("sink", s.sinks[i].Type()).
		WithField("event_type", event.GetEvent().GetName()).
		WithField("suppressed", suppressed).
		WithContext(ctx).
		Error("Failed to send event to sink")
}

// newFastConfirmationData converts a fast_confirmation SSE event. current_slot
// is only sent by beacon nodes that implement beacon-APIs #616.
func newFastConfirmationData(ev *eth2v1.FastConfirmationEvent) *v1.FastConfirmationData {
	data := &v1.FastConfirmationData{
		Slot:  uint64(ev.Slot),
		Block: xatuethv1.RootAsString(ev.Block),
	}

	if ev.CurrentSlot != nil {
		currentSlot := uint64(*ev.CurrentSlot)
		data.CurrentSlot = &currentSlot
	}

	return data
}
