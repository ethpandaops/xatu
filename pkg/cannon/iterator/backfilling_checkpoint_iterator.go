package iterator

import (
	"context"
	"fmt"
	"time"

	"github.com/ethpandaops/ethwallclock"
	apiv1 "github.com/ethpandaops/go-eth2-client/api/v1"
	"github.com/ethpandaops/go-eth2-client/spec"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/pkg/errors"
	"github.com/sirupsen/logrus"
	"go.opentelemetry.io/otel/attribute"
	"go.opentelemetry.io/otel/trace"

	"github.com/ethpandaops/xatu/pkg/cannon/coordinator"
	"github.com/ethpandaops/xatu/pkg/cannon/ethereum"
	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

type BackfillingCheckpoint struct {
	log               observability.ContextualLogger
	cannonType        xatu.CannonType
	coordinator       locationStore
	wallclock         *ethwallclock.EthereumBeaconChain
	networkID         string
	networkName       string
	metrics           *BackfillingCheckpointMetrics
	chain             checkpointSource
	checkpointName    string
	lookAheadDistance int
	config            *BackfillingCheckpointConfig
	activationFork    spec.DataVersion
	// endFork, when set, is the fork the type stops at: the head never passes the epoch before it.
	endFork *spec.DataVersion
	// epochsBeforeFork is how many epochs before its activation fork the type's backfill reaches.
	epochsBeforeFork phase0.Epoch

	// lastBackfill is the last backfill step handed out; seeing its first epoch again means it never committed.
	lastBackfill *backfillStep
	// isolateFrom is the lowest epoch of an uncommitted batch; steps at or above it cover one epoch.
	isolateFrom *phase0.Epoch
	// unrecorded is a backfill step whose events were written but whose marker update failed.
	unrecorded *backfillStep
}

// backfillStep is the epoch range of one backfill step, walking down from first to lowest.
type backfillStep struct {
	first, lowest phase0.Epoch
}

// locationStore persists cannon locations; the coordinator client in production.
type locationStore interface {
	GetCannonLocation(ctx context.Context, typ xatu.CannonType, networkID string) (*xatu.CannonLocation, error)
	UpsertCannonLocationRequest(ctx context.Context, location *xatu.CannonLocation) error
}

// checkpointSource reports finality and fork activation; the beacon node in production.
type checkpointSource interface {
	Finality() (*apiv1.Finality, error)
	ForkEpoch(fork spec.DataVersion) (phase0.Epoch, error)
}

// beaconCheckpointSource adapts the cannon beacon node to checkpointSource.
type beaconCheckpointSource struct {
	beacon *ethereum.BeaconNode
}

func (s beaconCheckpointSource) Finality() (*apiv1.Finality, error) {
	return s.beacon.Node().Finality()
}

func (s beaconCheckpointSource) ForkEpoch(fork spec.DataVersion) (phase0.Epoch, error) {
	forkEpoch, err := s.beacon.Metadata().Spec.ForkEpochs.GetByName(fork.String())
	if err != nil {
		return 0, err
	}

	return forkEpoch.Epoch, nil
}

const (
	logKeyNextEpoch   = "next_epoch"
	logKeyLowestEpoch = "lowest_epoch"
)

type BackfillingCheckpointDirection string

const (
	BackfillingCheckpointDirectionBackfill BackfillingCheckpointDirection = "backfill"
	BackfillingCheckpointDirectionHead     BackfillingCheckpointDirection = "head"
)

type BackFillingCheckpointNextResponse struct {
	Next       phase0.Epoch
	LookAheads []phase0.Epoch
	Direction  BackfillingCheckpointDirection

	// epochs is the step in processing order; empty means Next alone.
	epochs []phase0.Epoch
}

// Epochs returns the step's epochs in processing order: Next alone for head steps, up to epochsPerBatch walking down for backfill.
func (r *BackFillingCheckpointNextResponse) Epochs() []phase0.Epoch {
	if len(r.epochs) == 0 {
		return []phase0.Epoch{r.Next}
	}

	return r.epochs
}

// LastEpoch is the epoch to pass to UpdateLocation, only after every epoch of the step is durably written.
func (r *BackFillingCheckpointNextResponse) LastEpoch() phase0.Epoch {
	epochs := r.Epochs()

	return epochs[len(epochs)-1]
}

func NewBackfillingCheckpoint(
	log observability.ContextualLogger, networkName, networkID string,
	cannonType xatu.CannonType,
	coordinatorClient coordinator.Coordinator,
	wallclock *ethwallclock.EthereumBeaconChain,
	metrics *BackfillingCheckpointMetrics,
	beacon *ethereum.BeaconNode,
	checkpoint string,
	lookAheadDistance int,
	config *BackfillingCheckpointConfig,
) *BackfillingCheckpoint {
	return &BackfillingCheckpoint{
		log: log.
			WithField("module", "cannon/iterator/backfilling_checkpoint_iterator").
			WithField("cannon_type", cannonType.String()),
		networkName:       networkName,
		networkID:         networkID,
		cannonType:        cannonType,
		coordinator:       coordinatorClient,
		wallclock:         wallclock,
		chain:             beaconCheckpointSource{beacon: beacon},
		metrics:           metrics,
		checkpointName:    checkpoint,
		lookAheadDistance: lookAheadDistance,
		config:            config,
	}
}

func (c *BackfillingCheckpoint) Start(ctx context.Context, activationFork spec.DataVersion) error {
	c.activationFork = activationFork

	// Check the backfill epoch is ok
	if c.shouldBackfill(ctx) {
		epoch, err := c.getEarliestPossibleBackfillEpoch()
		if err != nil {
			return errors.Wrap(err, "failed to calculate target backfill epoch")
		}

		c.log.WithFields(logrus.Fields{
			"backfill_target_epoch": epoch,
			"epochs_per_batch":      c.config.epochsPerBatch(),
		}).WithContext(ctx).Info("Backfilling is enabled")
	} else {
		c.log.WithContext(ctx).Info("Backfilling is disabled")
	}

	return nil
}

// StartUntil starts the iterator for a type that only exists before endFork.
func (c *BackfillingCheckpoint) StartUntil(ctx context.Context, activationFork, endFork spec.DataVersion) error {
	c.endFork = &endFork

	return c.Start(ctx, activationFork)
}

// StartEarly starts the iterator for a type whose data starts epochsBeforeFork epochs before its activation fork.
func (c *BackfillingCheckpoint) StartEarly(ctx context.Context, activationFork spec.DataVersion, epochsBeforeFork phase0.Epoch) error {
	c.epochsBeforeFork = epochsBeforeFork

	return c.Start(ctx, activationFork)
}

// UpdateLocation records epoch as processed in direction; callers only call it once the epoch's events are written.
func (c *BackfillingCheckpoint) UpdateLocation(ctx context.Context, epoch phase0.Epoch, direction BackfillingCheckpointDirection) error {
	err := c.updateLocation(ctx, epoch, direction)

	if direction == BackfillingCheckpointDirectionBackfill {
		switch last := c.lastBackfill; {
		case err == nil:
			c.unrecorded = nil
		case last != nil && epoch == last.lowest:
			c.unrecorded = last
		}
	}

	return err
}

// recordWrittenStep retries the marker update of a backfill step whose events are already written, instead of deriving it again.
func (c *BackfillingCheckpoint) recordWrittenStep(ctx context.Context) error {
	step := c.unrecorded
	if step == nil {
		return nil
	}

	location, err := c.coordinator.GetCannonLocation(ctx, c.cannonType, c.networkID)
	if err != nil {
		return errors.Wrap(err, "failed to get cannon location")
	}

	if location == nil {
		c.unrecorded = nil

		return nil
	}

	marker, err := c.GetMarker(location)
	if err != nil {
		return errors.Wrap(err, "failed to get marker from location")
	}

	// Something else moved the marker since the step was handed out; carry on from where it points now.
	if marker.GetBackfillEpoch() != int64(step.first)+1 { //nolint:gosec // epochs fit int64
		c.unrecorded = nil

		return nil
	}

	c.log.WithFields(logrus.Fields{
		logKeyNextEpoch:   step.first,
		logKeyLowestEpoch: step.lowest,
	}).WithContext(ctx).Warn("Retrying the marker update of a written backfill step")

	if err := c.UpdateLocation(ctx, step.lowest, BackfillingCheckpointDirectionBackfill); err != nil {
		return errors.Wrap(err, "failed to record written backfill step")
	}

	return nil
}

func (c *BackfillingCheckpoint) updateLocation(ctx context.Context, epoch phase0.Epoch, direction BackfillingCheckpointDirection) error {
	location, err := c.coordinator.GetCannonLocation(ctx, c.cannonType, c.networkID)
	if err != nil {
		return errors.Wrap(err, "failed to get cannon location")
	}

	if location == nil {
		location, err = c.createLocationFromEpochNumber(epoch, epoch)
		if err != nil {
			return errors.Wrap(err, "failed to create fresh location from epoch number")
		}
	}

	marker, err := c.GetMarker(location)
	if err != nil {
		return errors.Wrap(err, "failed to get marker from location")
	}

	switch direction {
	case BackfillingCheckpointDirectionHead:
		marker.FinalizedEpoch = uint64(epoch)
	case BackfillingCheckpointDirectionBackfill:
		marker.BackfillEpoch = int64(epoch)
	default:
		return errors.Errorf("unknown direction (%s) when updating cannon location", direction)
	}

	newLocation, err := c.createLocationFromEpochNumber(phase0.Epoch(marker.FinalizedEpoch), phase0.Epoch(marker.BackfillEpoch))
	if err != nil {
		return errors.Wrap(err, "failed to create location from epoch number")
	}

	c.log.WithFields(logrus.Fields{
		"direction": direction,
		"epoch":     epoch,
	}).WithContext(ctx).Debug("Updating cannon location")

	err = c.coordinator.UpsertCannonLocationRequest(ctx, newLocation)
	if err != nil {
		return errors.Wrap(err, "failed to update cannon location")
	}

	c.log.WithFields(logrus.Fields{
		"direction": direction,
		"epoch":     epoch,
	}).WithContext(ctx).Debug("Updated cannon location")

	c.metrics.SetBackfillEpoch(c.cannonType.String(), c.networkName, c.checkpointName, float64(marker.BackfillEpoch))
	c.metrics.SetFinalizedEpoch(c.cannonType.String(), c.networkName, c.checkpointName, float64(marker.FinalizedEpoch))

	return nil
}

func (c *BackfillingCheckpoint) Next(ctx context.Context) (rsp *BackFillingCheckpointNextResponse, err error) {
	ctx, span := observability.Tracer().Start(ctx,
		"BackfillingCheckpoint.Next",
		trace.WithAttributes(
			attribute.String("network", c.networkName),
			attribute.String("cannon_type", c.cannonType.String()),
			attribute.String("network_id", c.networkID),
		),
	)
	defer func() {
		if err != nil {
			span.RecordError(err)
		} else if rsp != nil {
			c.log.WithFields(logrus.Fields{
				logKeyNextEpoch: rsp.Next,
				"direction":     rsp.Direction,
				"look_aheads":   rsp.LookAheads,
			}).WithContext(ctx).Debug("Returning next epoch")

			span.SetAttributes(attribute.Int64("next_epoch", int64(rsp.Next)))
			span.SetAttributes(attribute.String("direction", string(rsp.Direction)))

			if rsp.LookAheads != nil {
				lookAheads := make([]int64, len(rsp.LookAheads))
				for i, epoch := range rsp.LookAheads {
					lookAheads[i] = int64(epoch)
				}

				span.SetAttributes(attribute.Int64Slice("look_aheads", lookAheads))
			}
		}

		span.End()
	}()

	if err := c.recordWrittenStep(ctx); err != nil {
		return nil, err
	}

	for {
		// Grab the current checkpoint from the beacon node
		checkpoint, err := c.fetchLatestCheckpoint(ctx)
		if err != nil {
			return nil, errors.Wrap(err, "failed to fetch latest checkpoint")
		}

		if checkpoint == nil {
			return nil, errors.New("checkpoint is nil")
		}

		c.metrics.SetFinalizedCheckpointEpoch(c.networkName, float64(checkpoint.Epoch))

		checkpoint, err = c.capAtEndFork(checkpoint)
		if err != nil {
			return nil, err
		}

		// Check where we are at from the coordinator
		location, err := c.coordinator.GetCannonLocation(ctx, c.cannonType, c.networkID)
		if err != nil {
			return nil, errors.Wrap(err, "failed to get cannon location")
		}

		// If location is empty we haven't started yet, start at the network default for the type. If the network default
		// is empty, we'll start at the checkpoint.

		// Default the backfill target epoch to the checkpoint epoch.
		backfillTargetEpoch := checkpoint.Epoch

		if c.shouldBackfill(ctx) {
			backfillTargetEpoch, err = c.getEarliestPossibleBackfillEpoch()
			if err != nil {
				return nil, errors.Wrap(err, "failed to get earliest possible backfill epoch")
			}
		}

		targetEpoch := phase0.Epoch(0)

		if c.activationFork != spec.DataVersionPhase0 {
			forkEpoch, errr := c.chain.ForkEpoch(c.activationFork)
			if errr != nil {
				return nil, errors.Wrap(errr, fmt.Sprintf("failed to get epoch for fork: %s", c.activationFork))
			}

			targetEpoch = forkEpoch
		}

		if checkpoint.Epoch < targetEpoch {
			// The current finalized checkpoint is before the activation of this cannon, so we should sleep until the next epoch.
			epoch := c.wallclock.Epochs().Current()

			sleepFor := time.Until(epoch.TimeWindow().End())

			c.log.WithFields(logrus.Fields{
				"current_epoch":         epoch.Number(),
				"sleep_for":             sleepFor.String(),
				"checkpoint_epoch":      checkpoint.Epoch,
				"backfill_target_epoch": backfillTargetEpoch,
			}).WithContext(ctx).Info("Sleeping until next epoch as the fork for the iterator is not yet active")

			time.Sleep(sleepFor)

			// Sleep for an additional 5 seconds to give the beacon node time to do epoch processing.
			time.Sleep(5 * time.Second)

			continue
		}

		if location == nil {
			// If the location is empty, we haven't started yet, so we should return the current checkpoint epoch.
			return &BackFillingCheckpointNextResponse{
				Next:       checkpoint.Epoch,
				LookAheads: c.calculateFinalizedLookAheads(checkpoint.Epoch, checkpoint.Epoch),
				Direction:  BackfillingCheckpointDirectionHead,
				epochs:     []phase0.Epoch{checkpoint.Epoch},
			}, nil
		}

		marker, err := c.GetMarker(location)
		if err != nil {
			return nil, errors.Wrap(err, "failed to get marker from location")
		}

		c.metrics.SetLag(c.cannonType.String(), c.networkName, BackfillingCheckpointDirectionHead, float64(checkpoint.Epoch-phase0.Epoch(marker.FinalizedEpoch)))
		//nolint:gosec // Only used for metrics
		c.metrics.SetLag(c.cannonType.String(), c.networkName, BackfillingCheckpointDirectionBackfill, float64(phase0.Epoch(marker.BackfillEpoch)-backfillTargetEpoch))

		if marker.FinalizedEpoch == 0 {
			// If the marker is empty, we haven't started yet, so we should return the current checkpoint.
			return &BackFillingCheckpointNextResponse{
				Next:       checkpoint.Epoch,
				LookAheads: c.calculateFinalizedLookAheads(checkpoint.Epoch, checkpoint.Epoch),
				Direction:  BackfillingCheckpointDirectionHead,
				epochs:     []phase0.Epoch{checkpoint.Epoch},
			}, nil
		}

		// If the head isn't up to date, we can return the next finalized epoch to process.
		if marker.FinalizedEpoch < uint64(checkpoint.Epoch) {
			next := phase0.Epoch(marker.FinalizedEpoch + 1)

			return &BackFillingCheckpointNextResponse{
				Next:       next,
				LookAheads: c.calculateFinalizedLookAheads(next, checkpoint.Epoch),
				Direction:  BackfillingCheckpointDirectionHead,
				epochs:     []phase0.Epoch{next},
			}, nil
		}

		// If the backfill hasn't completed, we can return the next backfill epoch to process.
		//nolint:gosec // marker.BackfillEpoch is an int64
		if c.shouldBackfill(ctx) && phase0.Epoch(marker.BackfillEpoch) > backfillTargetEpoch {
			next := phase0.Epoch(marker.BackfillEpoch - 1)
			epochs := backfillEpochs(next, backfillTargetEpoch, c.backfillStepSize(ctx, next))

			c.lastBackfill = &backfillStep{first: epochs[0], lowest: epochs[len(epochs)-1]}

			c.log.WithFields(logrus.Fields{
				logKeyNextEpoch: next,
				"last_epoch":    epochs[len(epochs)-1],
				"target_epoch":  backfillTargetEpoch,
			}).WithContext(ctx).Info("Derived next backfill epoch to process")

			return &BackFillingCheckpointNextResponse{
				Next:       next,
				LookAheads: c.calculateBackfillingLookAheads(next, backfillTargetEpoch),
				Direction:  BackfillingCheckpointDirectionBackfill,
				epochs:     epochs,
			}, nil
		}

		// The backfill is done, and the finalized epoch is up to date - we can sleep until the next epoch.
		if checkpoint.Epoch == phase0.Epoch(marker.FinalizedEpoch) {
			// Sleep until the next epoch
			epoch := c.wallclock.Epochs().Current()

			sleepFor := time.Until(epoch.TimeWindow().End())

			c.log.WithFields(logrus.Fields{
				"wallclock_epoch":       epoch.Number(),
				"sleep_for":             sleepFor.String(),
				"finalized_epoch":       checkpoint.Epoch,
				"backfill_epoch_marker": marker.BackfillEpoch,
				"head_epoch_marker":     marker.FinalizedEpoch,
				"backfill_epoch_target": backfillTargetEpoch,
			}).WithContext(ctx).Info("Sleeping until next epoch")

			time.Sleep(sleepFor)

			// Sleep for an additional 5 seconds to give the beacon node time to do epoch processing.
			time.Sleep(5 * time.Second)

			continue
		}

		// Log the current state for debugging
		c.log.WithFields(logrus.Fields{
			"marker_finalized_epoch": marker.FinalizedEpoch,
			"marker_backfill_epoch":  marker.BackfillEpoch,
			"checkpoint_epoch":       checkpoint.Epoch,
			"backfill_target_epoch":  backfillTargetEpoch,
		}).WithContext(ctx).Info("Current state before returning unknown state")

		return nil, errors.New("unknown state")
	}
}

// capAtEndFork holds the checkpoint at the last epoch before the end fork, if the type has one.
func (c *BackfillingCheckpoint) capAtEndFork(checkpoint *phase0.Checkpoint) (*phase0.Checkpoint, error) {
	if c.endFork == nil {
		return checkpoint, nil
	}

	forkEpoch, err := c.chain.ForkEpoch(*c.endFork)
	if err != nil {
		return nil, errors.Wrap(err, fmt.Sprintf("failed to get epoch for fork: %s", *c.endFork))
	}

	if forkEpoch == 0 {
		return nil, fmt.Errorf("no epochs before fork %s", *c.endFork)
	}

	if checkpoint.Epoch < forkEpoch {
		return checkpoint, nil
	}

	return &phase0.Checkpoint{Epoch: forkEpoch - 1}, nil
}

func (c *BackfillingCheckpoint) shouldBackfill(ctx context.Context) bool {
	return c.config.Backfill.Enabled
}

func (c *BackfillingCheckpoint) fetchLatestCheckpoint(ctx context.Context) (*phase0.Checkpoint, error) {
	_, span := observability.Tracer().Start(ctx,
		"BackfillingCheckpoint.FetchLatestEpoch",
	)
	defer span.End()

	finality, err := c.chain.Finality()
	if err != nil {
		return nil, errors.Wrap(err, "failed to fetch finality")
	}

	if c.checkpointName == "justified" {
		return finality.Justified, nil
	}

	if c.checkpointName == "finalized" {
		return finality.Finalized, nil
	}

	return nil, errors.Errorf("unknown checkpoint name %s", c.checkpointName)
}

// backfillStepSize retries a batch that never committed one epoch at a time, so the marker stops right above a failing epoch.
func (c *BackfillingCheckpoint) backfillStepSize(ctx context.Context, next phase0.Epoch) uint64 {
	if last := c.lastBackfill; last != nil && last.first == next && last.lowest < last.first {
		lowest := last.lowest
		c.isolateFrom = &lowest

		c.metrics.IncBackfillBatchFallbacks(c.cannonType.String(), c.networkName)

		c.log.WithFields(logrus.Fields{
			logKeyNextEpoch:   next,
			logKeyLowestEpoch: lowest,
		}).WithContext(ctx).Warn("Backfill batch did not commit, retrying its epochs one at a time")
	}

	if c.isolateFrom != nil {
		if next >= *c.isolateFrom {
			return 1
		}

		c.isolateFrom = nil
	}

	return c.config.epochsPerBatch()
}

// calculateBackfillingLookAheads preloads the current batch and the one after it, or lookAheadDistance epochs if more.
func (c *BackfillingCheckpoint) calculateBackfillingLookAheads(epoch, target phase0.Epoch) []phase0.Epoch {
	//nolint:gosec // lookAheadDistance is a small positive constant
	count := max(uint64(c.lookAheadDistance), 2*c.config.epochsPerBatch())

	return backfillLookAheads(epoch, target, count)
}

func (c *BackfillingCheckpoint) calculateFinalizedLookAheads(epoch, finalizedEpoch phase0.Epoch) []phase0.Epoch {
	epochs := []phase0.Epoch{}

	for i := 0; i < c.lookAheadDistance; i++ {
		e := epoch + phase0.Epoch(i)
		if e >= finalizedEpoch {
			break
		}

		epochs = append(epochs, e)
	}

	return epochs
}

func (c *BackfillingCheckpoint) GetMarker(location *xatu.CannonLocation) (*xatu.BackfillingCheckpointMarker, error) {
	if location == nil {
		return nil, errors.New("location is nil")
	}

	var marker *xatu.BackfillingCheckpointMarker

	switch location.Type {
	case xatu.CannonType_BEACON_API_ETH_V1_PROPOSER_DUTY:
		marker = location.GetEthV1BeaconProposerDuty().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION:
		marker = location.GetEthV2BeaconBlockElaboratedAttestation().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_VALIDATORS:
		marker = location.GetEthV1BeaconValidators().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ATTESTER_SLASHING:
		marker = location.GetEthV2BeaconBlockAttesterSlashing().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_PROPOSER_SLASHING:
		marker = location.GetEthV2BeaconBlockProposerSlashing().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_BLS_TO_EXECUTION_CHANGE:
		marker = location.GetEthV2BeaconBlockBlsToExecutionChange().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_TRANSACTION:
		marker = location.GetEthV2BeaconBlockExecutionTransaction().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT:
		marker = location.GetEthV2BeaconBlockVoluntaryExit().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_DEPOSIT:
		marker = location.GetEthV2BeaconBlockDeposit().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_WITHDRAWAL:
		marker = location.GetEthV2BeaconBlockWithdrawal().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK:
		marker = location.GetEthV2BeaconBlock().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_BLOB_SIDECAR:
		marker = location.GetEthV1BeaconBlobSidecar().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_COMMITTEE:
		marker = location.GetEthV1BeaconCommittee().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE:
		marker = location.GetEthV1BeaconSyncCommittee().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_SYNC_AGGREGATE:
		marker = location.GetEthV2BeaconBlockSyncAggregate().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_DEPOSIT:
		marker = location.GetEthV2BeaconBlockExecutionRequestDeposit().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_WITHDRAWAL:
		marker = location.GetEthV2BeaconBlockExecutionRequestWithdrawal().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_CONSOLIDATION:
		marker = location.GetEthV2BeaconBlockExecutionRequestConsolidation().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_BLOCK_REWARD:
		marker = location.GetEthV1BeaconBlockReward().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_ATTESTATION_REWARD:
		marker = location.GetEthV1BeaconAttestationReward().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_PHASE0_REWARD:
		marker = location.GetEthV1BeaconPhase0Reward().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE_REWARD:
		marker = location.GetEthV1BeaconSyncCommitteeReward().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_RANDAO:
		marker = location.GetEthV1BeaconStateRandao().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_FINALITY_CHECKPOINT:
		marker = location.GetEthV1BeaconStateFinalityCheckpoint().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PENDING_DEPOSIT:
		marker = location.GetEthV1BeaconStatePendingDeposit().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PENDING_PARTIAL_WITHDRAWAL:
		marker = location.GetEthV1BeaconStatePendingPartialWithdrawal().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PENDING_CONSOLIDATION:
		marker = location.GetEthV1BeaconStatePendingConsolidation().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PTC_MEMBER:
		marker = location.GetEthV1BeaconStatePtcMember().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_BUILDER:
		marker = location.GetEthV1BeaconStateBuilder().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_PAYMENT:
		marker = location.GetEthV1BeaconStateBuilderPendingPayment().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_WITHDRAWAL:
		marker = location.GetEthV1BeaconStateBuilderPendingWithdrawal().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_EXECUTION_PAYLOAD_AVAILABILITY:
		marker = location.GetEthV1BeaconStateExecutionPayloadAvailability().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_GRAFFITI:
		marker = location.GetEthV2BeaconBlockGraffiti().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST:
		marker = location.GetEthV2BeaconBlockAccessList().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_PAYLOAD_ATTESTATION:
		marker = location.GetEthV2BeaconBlockPayloadAttestation().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_PAYLOAD_BID:
		marker = location.GetEthV2BeaconBlockExecutionPayloadBid().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_DEPOSIT:
		marker = location.GetEthV2BeaconBlockExecutionRequestBuilderDeposit().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_EXIT:
		marker = location.GetEthV2BeaconBlockExecutionRequestBuilderExit().GetBackfillingCheckpointMarker()
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST_SUMMARY:
		marker = location.GetEthV2BeaconBlockAccessListSummary().GetBackfillingCheckpointMarker()
	default:
		return nil, errors.Errorf("unknown cannon type %s", location.Type)
	}

	if marker == nil {
		marker = &xatu.BackfillingCheckpointMarker{
			BackfillEpoch: -1,
		}
	}

	return marker, nil
}

func (c *BackfillingCheckpoint) getEarliestPossibleBackfillEpoch() (phase0.Epoch, error) {
	// The earliest epoch for the type is its activation fork, e.g. DENEB for blob sidecars.
	activationEpoch := phase0.Epoch(0)

	if c.activationFork != spec.DataVersionPhase0 {
		forkEpoch, err := c.chain.ForkEpoch(c.activationFork)
		if err != nil {
			return 0, errors.Wrap(err, "failed to get fork epoch")
		}

		activationEpoch = forkEpoch - min(forkEpoch, c.epochsBeforeFork)
	}

	return backfillTargetEpoch(activationEpoch, c.config.Backfill.ToEpoch), nil
}

// backfillTargetEpoch is the configured toEpoch, never earlier than the type's activation epoch.
func backfillTargetEpoch(activationEpoch, toEpoch phase0.Epoch) phase0.Epoch {
	if toEpoch > activationEpoch {
		return toEpoch
	}

	return activationEpoch
}

func (c *BackfillingCheckpoint) createLocationFromEpochNumber(finalized, backfill phase0.Epoch) (*xatu.CannonLocation, error) {
	location := &xatu.CannonLocation{
		NetworkId: c.networkID,
		Type:      c.cannonType,
	}

	marker := &xatu.BackfillingCheckpointMarker{
		FinalizedEpoch: uint64(finalized),
		BackfillEpoch:  int64(backfill),
	}

	switch c.cannonType {
	case xatu.CannonType_BEACON_API_ETH_V1_PROPOSER_DUTY:
		location.Data = &xatu.CannonLocation_EthV1BeaconProposerDuty{
			EthV1BeaconProposerDuty: &xatu.CannonLocationEthV1BeaconProposerDuty{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockElaboratedAttestation{
			EthV2BeaconBlockElaboratedAttestation: &xatu.CannonLocationEthV2BeaconBlockElaboratedAttestation{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_VALIDATORS:
		location.Data = &xatu.CannonLocation_EthV1BeaconValidators{
			EthV1BeaconValidators: &xatu.CannonLocationEthV1BeaconValidators{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ATTESTER_SLASHING:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockAttesterSlashing{
			EthV2BeaconBlockAttesterSlashing: &xatu.CannonLocationEthV2BeaconBlockAttesterSlashing{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_PROPOSER_SLASHING:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockProposerSlashing{
			EthV2BeaconBlockProposerSlashing: &xatu.CannonLocationEthV2BeaconBlockProposerSlashing{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_BLS_TO_EXECUTION_CHANGE:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockBlsToExecutionChange{
			EthV2BeaconBlockBlsToExecutionChange: &xatu.CannonLocationEthV2BeaconBlockBlsToExecutionChange{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_TRANSACTION:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockExecutionTransaction{
			EthV2BeaconBlockExecutionTransaction: &xatu.CannonLocationEthV2BeaconBlockExecutionTransaction{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockVoluntaryExit{
			EthV2BeaconBlockVoluntaryExit: &xatu.CannonLocationEthV2BeaconBlockVoluntaryExit{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_DEPOSIT:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockDeposit{
			EthV2BeaconBlockDeposit: &xatu.CannonLocationEthV2BeaconBlockDeposit{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_WITHDRAWAL:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockWithdrawal{
			EthV2BeaconBlockWithdrawal: &xatu.CannonLocationEthV2BeaconBlockWithdrawal{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlock{
			EthV2BeaconBlock: &xatu.CannonLocationEthV2BeaconBlock{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_BLOB_SIDECAR:
		location.Data = &xatu.CannonLocation_EthV1BeaconBlobSidecar{
			EthV1BeaconBlobSidecar: &xatu.CannonLocationEthV1BeaconBlobSidecar{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_COMMITTEE:
		location.Data = &xatu.CannonLocation_EthV1BeaconCommittee{
			EthV1BeaconCommittee: &xatu.CannonLocationEthV1BeaconCommittee{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE:
		location.Data = &xatu.CannonLocation_EthV1BeaconSyncCommittee{
			EthV1BeaconSyncCommittee: &xatu.CannonLocationEthV1BeaconSyncCommittee{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_SYNC_AGGREGATE:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockSyncAggregate{
			EthV2BeaconBlockSyncAggregate: &xatu.CannonLocationEthV2BeaconBlockSyncAggregate{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_DEPOSIT:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockExecutionRequestDeposit{
			EthV2BeaconBlockExecutionRequestDeposit: &xatu.CannonLocationEthV2BeaconBlockExecutionRequestDeposit{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_WITHDRAWAL:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockExecutionRequestWithdrawal{
			EthV2BeaconBlockExecutionRequestWithdrawal: &xatu.CannonLocationEthV2BeaconBlockExecutionRequestWithdrawal{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_CONSOLIDATION:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockExecutionRequestConsolidation{
			EthV2BeaconBlockExecutionRequestConsolidation: &xatu.CannonLocationEthV2BeaconBlockExecutionRequestConsolidation{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_BLOCK_REWARD:
		location.Data = &xatu.CannonLocation_EthV1BeaconBlockReward{
			EthV1BeaconBlockReward: &xatu.CannonLocationEthV1BeaconBlockReward{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_ATTESTATION_REWARD:
		location.Data = &xatu.CannonLocation_EthV1BeaconAttestationReward{
			EthV1BeaconAttestationReward: &xatu.CannonLocationEthV1BeaconAttestationReward{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_PHASE0_REWARD:
		location.Data = &xatu.CannonLocation_EthV1BeaconPhase0Reward{
			EthV1BeaconPhase0Reward: &xatu.CannonLocationEthV1BeaconPhase0Reward{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE_REWARD:
		location.Data = &xatu.CannonLocation_EthV1BeaconSyncCommitteeReward{
			EthV1BeaconSyncCommitteeReward: &xatu.CannonLocationEthV1BeaconSyncCommitteeReward{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_RANDAO:
		location.Data = &xatu.CannonLocation_EthV1BeaconStateRandao{
			EthV1BeaconStateRandao: &xatu.CannonLocationEthV1BeaconStateRandao{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_FINALITY_CHECKPOINT:
		location.Data = &xatu.CannonLocation_EthV1BeaconStateFinalityCheckpoint{
			EthV1BeaconStateFinalityCheckpoint: &xatu.CannonLocationEthV1BeaconStateFinalityCheckpoint{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PENDING_DEPOSIT:
		location.Data = &xatu.CannonLocation_EthV1BeaconStatePendingDeposit{
			EthV1BeaconStatePendingDeposit: &xatu.CannonLocationEthV1BeaconStatePendingDeposit{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PENDING_PARTIAL_WITHDRAWAL:
		location.Data = &xatu.CannonLocation_EthV1BeaconStatePendingPartialWithdrawal{
			EthV1BeaconStatePendingPartialWithdrawal: &xatu.CannonLocationEthV1BeaconStatePendingPartialWithdrawal{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PENDING_CONSOLIDATION:
		location.Data = &xatu.CannonLocation_EthV1BeaconStatePendingConsolidation{
			EthV1BeaconStatePendingConsolidation: &xatu.CannonLocationEthV1BeaconStatePendingConsolidation{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_PTC_MEMBER:
		location.Data = &xatu.CannonLocation_EthV1BeaconStatePtcMember{
			EthV1BeaconStatePtcMember: &xatu.CannonLocationEthV1BeaconStatePtcMember{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_BUILDER:
		location.Data = &xatu.CannonLocation_EthV1BeaconStateBuilder{
			EthV1BeaconStateBuilder: &xatu.CannonLocationEthV1BeaconStateBuilder{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_PAYMENT:
		location.Data = &xatu.CannonLocation_EthV1BeaconStateBuilderPendingPayment{
			EthV1BeaconStateBuilderPendingPayment: &xatu.CannonLocationEthV1BeaconStateBuilderPendingPayment{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_BUILDER_PENDING_WITHDRAWAL:
		location.Data = &xatu.CannonLocation_EthV1BeaconStateBuilderPendingWithdrawal{
			EthV1BeaconStateBuilderPendingWithdrawal: &xatu.CannonLocationEthV1BeaconStateBuilderPendingWithdrawal{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V1_BEACON_STATE_EXECUTION_PAYLOAD_AVAILABILITY:
		location.Data = &xatu.CannonLocation_EthV1BeaconStateExecutionPayloadAvailability{
			EthV1BeaconStateExecutionPayloadAvailability: &xatu.CannonLocationEthV1BeaconStateExecutionPayloadAvailability{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_GRAFFITI:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockGraffiti{
			EthV2BeaconBlockGraffiti: &xatu.CannonLocationEthV2BeaconBlockGraffiti{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockAccessList{
			EthV2BeaconBlockAccessList: &xatu.CannonLocationEthV2BeaconBlockAccessList{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_PAYLOAD_ATTESTATION:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockPayloadAttestation{
			EthV2BeaconBlockPayloadAttestation: &xatu.CannonLocationEthV2BeaconBlockPayloadAttestation{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_PAYLOAD_BID:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockExecutionPayloadBid{
			EthV2BeaconBlockExecutionPayloadBid: &xatu.CannonLocationEthV2BeaconBlockExecutionPayloadBid{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_DEPOSIT:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockExecutionRequestBuilderDeposit{
			EthV2BeaconBlockExecutionRequestBuilderDeposit: &xatu.CannonLocationEthV2BeaconBlockExecutionRequestBuilderDeposit{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_REQUEST_BUILDER_EXIT:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockExecutionRequestBuilderExit{
			EthV2BeaconBlockExecutionRequestBuilderExit: &xatu.CannonLocationEthV2BeaconBlockExecutionRequestBuilderExit{
				BackfillingCheckpointMarker: marker,
			},
		}
	case xatu.CannonType_BEACON_API_ETH_V2_BEACON_BLOCK_ACCESS_LIST_SUMMARY:
		location.Data = &xatu.CannonLocation_EthV2BeaconBlockAccessListSummary{
			EthV2BeaconBlockAccessListSummary: &xatu.CannonLocationEthV2BeaconBlockAccessListSummary{
				BackfillingCheckpointMarker: marker,
			},
		}
	default:
		return location, errors.Errorf("unknown cannon type %s", location.Type)
	}

	return location, nil
}
