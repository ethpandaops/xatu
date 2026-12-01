package clmimicry

import (
	"context"
	"fmt"
	"time"

	"github.com/google/uuid"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/types/known/timestamppb"
	"google.golang.org/protobuf/types/known/wrapperspb"

	"github.com/ethpandaops/xatu/pkg/proto/libp2p"
	"github.com/ethpandaops/xatu/pkg/proto/libp2p/gossipsub"
	"github.com/ethpandaops/xatu/pkg/proto/xatu"
)

func (p *Processor) handleGossipDataColumnSidecar(
	ctx context.Context,
	clientMeta *xatu.ClientMeta,
	event *TraceEvent,
	payload *TraceEventDataColumnSidecar,
) error {
	data, err := dataColumnSidecarProto(payload)
	if err != nil {
		return err
	}

	metadata, ok := proto.Clone(clientMeta).(*xatu.ClientMeta)
	if !ok {
		return fmt.Errorf("failed to clone client metadata")
	}

	additionalData, err := p.createAdditionalGossipSubDataColumnSidecarData(payload, event.Timestamp)
	if err != nil {
		return fmt.Errorf("failed to create additional data: %w", err)
	}

	metadata.AdditionalData = &xatu.ClientMeta_Libp2PTraceGossipsubDataColumnSidecar{
		Libp2PTraceGossipsubDataColumnSidecar: additionalData,
	}

	decoratedEvent := &xatu.DecoratedEvent{
		Event: &xatu.Event{
			Name:       xatu.Event_LIBP2P_TRACE_GOSSIPSUB_DATA_COLUMN_SIDECAR,
			DateTime:   timestamppb.New(event.Timestamp.Add(p.clockDrift)),
			SourceTime: traceSourceTime(event),
			Id:         uuid.New().String(),
		},
		Meta: &xatu.Meta{
			Client: metadata,
		},
		Data: &xatu.DecoratedEvent_Libp2PTraceGossipsubDataColumnSidecar{
			Libp2PTraceGossipsubDataColumnSidecar: data,
		},
	}

	return p.output.HandleDecoratedEvent(ctx, decoratedEvent)
}

//nolint:gosec // int -> uint32 common conversion pattern in xatu.
func (p *Processor) createAdditionalGossipSubDataColumnSidecarData(
	payload *TraceEventDataColumnSidecar,
	timestamp time.Time,
) (*xatu.ClientMeta_AdditionalLibP2PTraceGossipSubDataColumnSidecarData, error) {
	wallclockSlot, wallclockEpoch, err := p.wallclock.FromTime(timestamp)
	if err != nil {
		return nil, fmt.Errorf("failed to get wallclock time: %w", err)
	}

	slotNumber, err := dataColumnSidecarSlot(payload)
	if err != nil {
		return nil, err
	}

	slot := p.wallclock.Slots().FromNumber(slotNumber)
	epoch := p.wallclock.Epochs().FromSlot(slotNumber)
	timestampAdjusted := timestamp.Add(p.clockDrift)

	return &xatu.ClientMeta_AdditionalLibP2PTraceGossipSubDataColumnSidecarData{
		WallclockSlot: &xatu.SlotV2{
			Number:        wrapperspb.UInt64(wallclockSlot.Number()),
			StartDateTime: timestamppb.New(wallclockSlot.TimeWindow().Start()),
		},
		WallclockEpoch: &xatu.EpochV2{
			Number:        wrapperspb.UInt64(wallclockEpoch.Number()),
			StartDateTime: timestamppb.New(wallclockEpoch.TimeWindow().Start()),
		},
		Epoch: &xatu.EpochV2{
			Number:        wrapperspb.UInt64(epoch.Number()),
			StartDateTime: timestamppb.New(epoch.TimeWindow().Start()),
		},
		Slot: &xatu.SlotV2{
			Number:        wrapperspb.UInt64(slotNumber),
			StartDateTime: timestamppb.New(slot.TimeWindow().Start()),
		},
		Propagation: &xatu.PropagationV2{
			SlotStartDiff: &wrapperspb.UInt64Value{
				Value: uint64(timestampAdjusted.Sub(slot.TimeWindow().Start()).Milliseconds()),
			},
		},
		Metadata:    &libp2p.TraceEventMetadata{PeerId: wrapperspb.String(payload.PeerID)},
		Topic:       wrapperspb.String(payload.Topic),
		MessageSize: wrapperspb.UInt32(uint32(payload.MsgSize)),
		MessageId:   wrapperspb.String(payload.MsgID),
	}, nil
}

// dataColumnSidecarProto projects a data column sidecar payload onto the
// gossipsub summary proto, handling both fork shapes.
//
// Gloas sidecars (EIP-7732) drop the signed block header, so proposer_index,
// state_root, parent_root and kzg_commitments_count have no source and are
// left unset; slot and block_root are carried directly on the sidecar.
func dataColumnSidecarProto(payload *TraceEventDataColumnSidecar) (*gossipsub.DataColumnSidecar, error) {
	switch {
	case payload.DataColumnSidecarGloas != nil:
		sidecar := payload.DataColumnSidecarGloas

		return &gossipsub.DataColumnSidecar{
			Index:     wrapperspb.UInt64(sidecar.GetIndex()),
			Slot:      wrapperspb.UInt64(uint64(sidecar.GetSlot())),
			BlockRoot: wrapperspb.String(fmt.Sprintf("0x%x", sidecar.GetBeaconBlockRoot())),
		}, nil
	case payload.DataColumnSidecar != nil:
		header := payload.DataColumnSidecar.GetSignedBlockHeader().GetHeader()

		blockRoot, err := header.HashTreeRoot()
		if err != nil {
			return nil, fmt.Errorf("failed to calculate block header hash tree root: %w", err)
		}

		return &gossipsub.DataColumnSidecar{
			Index:               wrapperspb.UInt64(payload.DataColumnSidecar.GetIndex()),
			Slot:                wrapperspb.UInt64(uint64(header.GetSlot())),
			ProposerIndex:       wrapperspb.UInt64(uint64(header.GetProposerIndex())),
			StateRoot:           wrapperspb.String(fmt.Sprintf("0x%x", header.GetStateRoot())),
			ParentRoot:          wrapperspb.String(fmt.Sprintf("0x%x", header.GetParentRoot())),
			BlockRoot:           wrapperspb.String(fmt.Sprintf("0x%x", blockRoot)),
			KzgCommitmentsCount: wrapperspb.UInt32(uint32(len(payload.DataColumnSidecar.GetKzgCommitments()))), //nolint:gosec // conversion fine.
		}, nil
	default:
		return nil, fmt.Errorf("handleGossipDataColumnSidecar() called with nil data column sidecar")
	}
}

// dataColumnSidecarSlot returns the slot of a data column sidecar payload,
// reading it from the Gloas sidecar directly or from the Fulu sidecar's
// signed block header.
func dataColumnSidecarSlot(payload *TraceEventDataColumnSidecar) (uint64, error) {
	switch {
	case payload.DataColumnSidecarGloas != nil:
		return uint64(payload.DataColumnSidecarGloas.GetSlot()), nil
	case payload.DataColumnSidecar != nil:
		return uint64(payload.DataColumnSidecar.GetSignedBlockHeader().GetHeader().GetSlot()), nil
	default:
		return 0, fmt.Errorf("handleGossipDataColumnSidecar() called with nil data column sidecar")
	}
}
