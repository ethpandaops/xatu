package event

import (
	"context"
	"math/big"
	"time"

	"github.com/ethpandaops/go-eth2-client/api"
	"github.com/ethpandaops/go-eth2-client/spec"
	"github.com/ethpandaops/go-eth2-client/spec/gloas"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	ssz "github.com/ferranbt/fastssz"
	"github.com/golang/snappy"
	"github.com/google/uuid"
	"github.com/pkg/errors"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/observability"
	"github.com/ethpandaops/xatu/pkg/proto/eth"
	v2 "github.com/ethpandaops/xatu/pkg/proto/eth/v2"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
	"github.com/ethpandaops/xatu/pkg/sentry/ethereum"
)

type ValidatorBlock struct {
	log        observability.ContextualLogger
	snapshot   *ValidatorBlockDataSnapshot
	event      *api.VersionedProposal
	epbs       *api.VersionedEPBSProposal
	beacon     *ethereum.BeaconNode
	clientMeta *xatu.ClientMeta
	id         uuid.UUID
}

type ValidatorBlockDataSnapshot struct {
	RequestAt       time.Time
	RequestDuration time.Duration
}

// NewValidatorBlock creates a validator block event from a v3 proposal before
// Gloas, or from an ePBS proposal from Gloas on; the other is nil. An ePBS
// proposal carries the execution payload only when the beacon node built it.
func NewValidatorBlock(
	log observability.ContextualLogger, event *api.VersionedProposal,
	epbs *api.VersionedEPBSProposal,
	snapshot *ValidatorBlockDataSnapshot,
	beacon *ethereum.BeaconNode,
	clientMeta *xatu.ClientMeta,
) *ValidatorBlock {
	return &ValidatorBlock{
		log:        log.WithField("event", "BEACON_API_ETH_V3_VALIDATOR_BLOCK"),
		event:      event,
		epbs:       epbs,
		snapshot:   snapshot,
		beacon:     beacon,
		clientMeta: clientMeta,
		id:         uuid.New(),
	}
}

func (e *ValidatorBlock) Decorate(_ context.Context) (*xatu.DecoratedEvent, error) {
	var (
		data *v2.EventBlockV2
		err  error
	)

	if e.epbs != nil {
		data, err = eth.NewEventBlockV2FromEPBSProposal(e.epbs)
	} else {
		data, err = eth.NewEventBlockV2FromVersionedProposal(e.event)
	}

	if err != nil {
		return nil, err
	}

	decoratedEvent := &xatu.DecoratedEvent{
		Event: &xatu.Event{
			Name:     xatu.Event_BEACON_API_ETH_V3_VALIDATOR_BLOCK,
			DateTime: timestamppb.New(e.snapshot.RequestAt),
			Id:       e.id.String(),
		},
		Meta: &xatu.Meta{
			Client: e.clientMeta,
		},
		Data: &xatu.DecoratedEvent_EthV3ValidatorBlock{
			EthV3ValidatorBlock: data,
		},
	}

	if err := e.addAdditionalData(decoratedEvent); err != nil {
		e.log.WithError(err).Error("Failed to get extra beacon block data")
	}

	return decoratedEvent, nil
}

func (e *ValidatorBlock) ShouldIgnore(_ context.Context) (bool, error) {
	return e.event == nil && e.epbs == nil, nil
}

func (e *ValidatorBlock) addAdditionalData(decoratedEvent *xatu.DecoratedEvent) error {
	additionalData, err := e.getAdditionalData()
	if err != nil {
		return err
	}

	decoratedEvent.Meta.Client.AdditionalData = &xatu.ClientMeta_EthV3ValidatorBlock{
		EthV3ValidatorBlock: additionalData,
	}

	return nil
}

func (e *ValidatorBlock) getAdditionalData() (*xatu.ClientMeta_AdditionalEthV3ValidatorBlockData, error) {
	if e.epbs != nil {
		return e.getEPBSAdditionalData()
	}

	proposalSlot, err := e.event.Slot()
	if err != nil {
		return nil, err
	}

	extra := e.newAdditionalData(e.event.Version, proposalSlot)

	var (
		txs                              [][]byte
		totalBytes, totalBytesCompressed uint64
	)

	addTxData := func(blockTxs [][]byte) {
		txs = blockTxs
	}

	switch e.event.Version {
	case spec.DataVersionPhase0:
		totalBytes, totalBytesCompressed, err = computeBlockSize(e.event.Phase0.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute phase0 block size")
		}
	case spec.DataVersionAltair:
		totalBytes, totalBytesCompressed, err = computeBlockSize(e.event.Altair.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute altair block size")
		}
	case spec.DataVersionBellatrix:
		totalBytes, totalBytesCompressed, err = computeBlockSize(e.event.Bellatrix.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute bellatrix block size")
		}

		bellatrixTxs := make([][]byte, len(e.event.Bellatrix.Body.ExecutionPayload.Transactions))
		for i, tx := range e.event.Bellatrix.Body.ExecutionPayload.Transactions {
			bellatrixTxs[i] = tx
		}

		addTxData(bellatrixTxs)
	case spec.DataVersionCapella:
		totalBytes, totalBytesCompressed, err = computeBlockSize(e.event.Capella.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute capella block size")
		}

		capellaTxs := make([][]byte, len(e.event.Capella.Body.ExecutionPayload.Transactions))
		for i, tx := range e.event.Capella.Body.ExecutionPayload.Transactions {
			capellaTxs[i] = tx
		}

		addTxData(capellaTxs)
	case spec.DataVersionDeneb:
		totalBytes, totalBytesCompressed, err = computeBlockSize(e.event.Deneb.Block.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute deneb block size")
		}

		denebTxs := make([][]byte, len(e.event.Deneb.Block.Body.ExecutionPayload.Transactions))
		for i, tx := range e.event.Deneb.Block.Body.ExecutionPayload.Transactions {
			denebTxs[i] = tx
		}

		addTxData(denebTxs)
	case spec.DataVersionElectra:
		totalBytes, totalBytesCompressed, err = computeBlockSize(e.event.Electra.Block.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute electra block size")
		}

		electraTxs := make([][]byte, len(e.event.Electra.Block.Body.ExecutionPayload.Transactions))
		for i, tx := range e.event.Electra.Block.Body.ExecutionPayload.Transactions {
			electraTxs[i] = tx
		}

		addTxData(electraTxs)
	case spec.DataVersionFulu:
		totalBytes, totalBytesCompressed, err = computeBlockSize(e.event.Fulu.Block.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute fulu block size")
		}

		fuluTxs := make([][]byte, len(e.event.Fulu.Block.Body.ExecutionPayload.Transactions))
		for i, tx := range e.event.Fulu.Block.Body.ExecutionPayload.Transactions {
			fuluTxs[i] = tx
		}

		addTxData(fuluTxs)
	default:
		e.log.WithError(err).Warn("Failed to get block message to compute block size. Missing fork version?")
	}

	e.setSizes(extra, totalBytes, totalBytesCompressed, txs)
	extra.ExecutionValue = bigString(e.event.ExecutionValue)
	extra.ConsensusValue = bigString(e.event.ConsensusValue)

	return extra, nil
}

// newAdditionalData returns the additional data common to every proposal.
func (e *ValidatorBlock) newAdditionalData(
	version spec.DataVersion,
	proposalSlot phase0.Slot,
) *xatu.ClientMeta_AdditionalEthV3ValidatorBlockData {
	slot := e.beacon.Metadata().Wallclock().Slots().FromNumber(uint64(proposalSlot))
	epoch := e.beacon.Metadata().Wallclock().Epochs().FromSlot(uint64(proposalSlot))

	extra := &xatu.ClientMeta_AdditionalEthV3ValidatorBlockData{
		Version:     version.String(),
		RequestedAt: timestamppb.New(e.snapshot.RequestAt),
		RequestDurationMs: &wrapperspb.UInt64Value{
			Value: safeUint64FromInt64(e.snapshot.RequestDuration.Milliseconds()),
		},
		Slot: &xatu.SlotV2{
			StartDateTime: timestamppb.New(slot.TimeWindow().Start()),
			Number:        &wrapperspb.UInt64Value{Value: uint64(proposalSlot)},
		},
		Epoch: &xatu.EpochV2{
			Number:        &wrapperspb.UInt64Value{Value: epoch.Number()},
			StartDateTime: timestamppb.New(epoch.TimeWindow().Start()),
		},
	}

	return extra
}

// setSizes sets the block and transaction sizes of the additional data.
func (*ValidatorBlock) setSizes(
	extra *xatu.ClientMeta_AdditionalEthV3ValidatorBlockData,
	totalBytes, totalBytesCompressed uint64,
	txs [][]byte,
) {
	var (
		txSize            int
		transactionsBytes []byte
	)

	for _, tx := range txs {
		txSize += len(tx)
		transactionsBytes = append(transactionsBytes, tx...)
	}

	extra.TotalBytes = wrapperspb.UInt64(totalBytes)
	extra.TotalBytesCompressed = wrapperspb.UInt64(totalBytesCompressed)
	extra.TransactionsCount = wrapperspb.UInt64(safeUint64FromInt64(int64(len(txs))))
	extra.TransactionsTotalBytes = wrapperspb.UInt64(safeUint64FromInt64(int64(txSize)))
	extra.TransactionsTotalBytesCompressed = wrapperspb.UInt64(uint64(len(snappy.Encode(nil, transactionsBytes))))
}

// bigString formats a proposal value as before, as its low 64 bits; nil is 0.
func bigString(value *big.Int) string {
	if value == nil {
		return "0"
	}

	return new(big.Int).SetUint64(value.Uint64()).String()
}

// getEPBSAdditionalData returns the additional data of an ePBS proposal. The
// block body has no execution payload, so block size is the body alone.
// Transactions come from the envelope when the beacon node built the payload; a
// builder's payload is not visible at proposal time.
func (e *ValidatorBlock) getEPBSAdditionalData() (*xatu.ClientMeta_AdditionalEthV3ValidatorBlockData, error) {
	proposalSlot, err := e.epbs.Slot()
	if err != nil {
		return nil, err
	}

	extra := e.newAdditionalData(e.epbs.Version, proposalSlot)

	var block *gloas.BeaconBlock

	if e.epbs.ExecutionPayloadIncluded {
		if e.epbs.GloasContents != nil {
			block = e.epbs.GloasContents.Block
		}
	} else {
		block = e.epbs.Gloas
	}

	var totalBytes, totalBytesCompressed uint64

	if block != nil && block.Body != nil {
		totalBytes, totalBytesCompressed, err = computeBlockSize(block.Body)
		if err != nil {
			e.log.WithError(err).Warn("Failed to compute gloas block size")
		}
	}

	var txs [][]byte

	if e.epbs.ExecutionPayloadIncluded {
		envelope, err := e.epbs.ExecutionPayloadEnvelope()
		if err == nil && envelope != nil && envelope.Payload != nil {
			txs = make([][]byte, len(envelope.Payload.Transactions))
			for i, tx := range envelope.Payload.Transactions {
				txs[i] = tx
			}
		}
	}

	e.setSizes(extra, totalBytes, totalBytesCompressed, txs)
	extra.ExecutionValue = bigString(e.epbs.ExecutionValue)
	extra.ConsensusValue = bigString(e.epbs.ConsensusValue)

	return extra, nil
}

func computeBlockSize(body ssz.Marshaler) (size, compressed uint64, err error) {
	sszData, err := ssz.MarshalSSZ(body)
	if err != nil {
		return size, compressed, errors.New("Failed to marshal (SSZ) block message")
	}

	size = uint64(len(sszData))
	compressed = uint64(len(snappy.Encode(nil, sszData)))

	return size, compressed, nil
}

func safeUint64FromInt64(value int64) uint64 {
	if value < 0 {
		return 0
	}

	return uint64(value)
}
