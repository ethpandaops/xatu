package eth

import (
	"errors"
	"fmt"
	"math/big"

	"github.com/ethpandaops/go-eth2-client/api"
	"github.com/ethpandaops/go-eth2-client/spec"
	"github.com/ethpandaops/go-eth2-client/spec/altair"
	"github.com/ethpandaops/go-eth2-client/spec/bellatrix"
	"github.com/ethpandaops/go-eth2-client/spec/capella"
	"github.com/ethpandaops/go-eth2-client/spec/deneb"
	"github.com/ethpandaops/go-eth2-client/spec/electra"
	"github.com/ethpandaops/go-eth2-client/spec/gloas"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/ethpandaops/go-eth2-client/spec/pq"
	"google.golang.org/protobuf/types/known/wrapperspb"

	v1 "github.com/ethpandaops/xatu/pkg/proto/eth/v1"
	v2 "github.com/ethpandaops/xatu/pkg/proto/eth/v2"
)

// baseFeePerGasFromLE converts the fork's little-endian 32-byte base fee
// representation to its decimal string form, matching the wire format the
// upstream library used to produce directly via BaseFeePerGas.
func baseFeePerGasFromLE(le [32]byte) string {
	var be [32]byte
	for i := 0; i < 32; i++ {
		be[i] = le[31-i]
	}

	return new(big.Int).SetBytes(be[:]).String()
}

// ErrBlindedProposal is returned for a blinded pre-Gloas proposal, which
// carries an execution payload header instead of the payload.
var ErrBlindedProposal = errors.New("blinded proposals are not supported")

func NewEventBlockV2FromVersionedProposal(proposal *api.VersionedProposal) (*v2.EventBlockV2, error) {
	if IsBlindedProposal(proposal) {
		return nil, ErrBlindedProposal
	}

	var data *v2.EventBlockV2

	switch proposal.Version {
	case spec.DataVersionPhase0:
		data = NewEventBlockFromPhase0(proposal.Phase0, nil)
	case spec.DataVersionAltair:
		data = NewEventBlockFromAltair(proposal.Altair, nil)
	case spec.DataVersionBellatrix:
		data = NewEventBlockFromBellatrix(proposal.Bellatrix, nil)
	case spec.DataVersionCapella:
		data = NewEventBlockFromCapella(proposal.Capella, nil)
	case spec.DataVersionDeneb:
		data = NewEventBlockFromDeneb(proposal.Deneb.Block, nil)
	case spec.DataVersionElectra:
		data = NewEventBlockFromElectra(proposal.Electra.Block, nil)
	case spec.DataVersionFulu:
		data = NewEventBlockFromFulu(proposal.Fulu.Block, nil)
	case spec.DataVersionGloas:
		data = NewEventBlockFromGloas(proposal.Gloas, nil)
	case spec.DataVersionPQ:
		data = NewEventBlockFromPQ(proposal.PQ, nil)
	default:
		return nil, fmt.Errorf("unsupported block version: %v", proposal.Version)
	}

	return data, nil
}

// IsBlindedProposal reports whether proposal is a blinded pre-Gloas proposal.
// From Gloas the payload is separate from the block, so the flag is ignored.
func IsBlindedProposal(proposal *api.VersionedProposal) bool {
	return proposal.Blinded && proposal.Version < spec.DataVersionGloas
}

func NewEventBlockV2FromVersionSignedBeaconBlock(block *spec.VersionedSignedBeaconBlock) (*v2.EventBlockV2, error) {
	var data *v2.EventBlockV2

	switch block.Version {
	case spec.DataVersionPhase0:
		data = NewEventBlockFromPhase0(block.Phase0.Message, &block.Phase0.Signature)
	case spec.DataVersionAltair:
		data = NewEventBlockFromAltair(block.Altair.Message, &block.Altair.Signature)
	case spec.DataVersionBellatrix:
		data = NewEventBlockFromBellatrix(block.Bellatrix.Message, &block.Bellatrix.Signature)
	case spec.DataVersionCapella:
		data = NewEventBlockFromCapella(block.Capella.Message, &block.Capella.Signature)
	case spec.DataVersionDeneb:
		data = NewEventBlockFromDeneb(block.Deneb.Message, &block.Deneb.Signature)
	case spec.DataVersionElectra:
		data = NewEventBlockFromElectra(block.Electra.Message, &block.Electra.Signature)
	case spec.DataVersionFulu:
		data = NewEventBlockFromFulu(block.Fulu.Message, &block.Fulu.Signature)
	case spec.DataVersionGloas:
		data = NewEventBlockFromGloas(block.Gloas.Message, &block.Gloas.Signature)
	case spec.DataVersionPQ:
		data = NewEventBlockFromPQ(block.PQ.Message, &block.PQ.XMSSSignature)
	default:
		return nil, fmt.Errorf("unsupported block version: %v", block.Version)
	}

	return data, nil
}

func NewEventBlockFromPhase0(block *phase0.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_PHASE0,
		Message: &v2.EventBlockV2_Phase0Block{
			Phase0Block: &v1.BeaconBlockV2{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v1.BeaconBlockBody{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromPhase0(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromPhase0(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}

func NewEventBlockFromAltair(block *altair.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_ALTAIR,
		Message: &v2.EventBlockV2_AltairBlock{
			AltairBlock: &v2.BeaconBlockAltairV2{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyAltairV2{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromPhase0(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromPhase0(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
					SyncAggregate: &v1.SyncAggregate{
						SyncCommitteeBits:      fmt.Sprintf("0x%x", block.Body.SyncAggregate.SyncCommitteeBits),
						SyncCommitteeSignature: block.Body.SyncAggregate.SyncCommitteeSignature.String(),
					},
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}

func NewEventBlockFromBellatrix(block *bellatrix.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_BELLATRIX,
		Message: &v2.EventBlockV2_BellatrixBlock{
			BellatrixBlock: &v2.BeaconBlockBellatrixV2{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyBellatrixV2{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromPhase0(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromPhase0(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
					SyncAggregate: &v1.SyncAggregate{
						SyncCommitteeBits:      fmt.Sprintf("0x%x", block.Body.SyncAggregate.SyncCommitteeBits),
						SyncCommitteeSignature: block.Body.SyncAggregate.SyncCommitteeSignature.String(),
					},
					ExecutionPayload: &v1.ExecutionPayloadV2{
						ParentHash:    block.Body.ExecutionPayload.ParentHash.String(),
						FeeRecipient:  block.Body.ExecutionPayload.FeeRecipient.String(),
						StateRoot:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.StateRoot[:]),
						ReceiptsRoot:  fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ReceiptsRoot[:]),
						LogsBloom:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.LogsBloom[:]),
						PrevRandao:    fmt.Sprintf("0x%x", block.Body.ExecutionPayload.PrevRandao[:]),
						BlockNumber:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlockNumber},
						GasLimit:      &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasLimit},
						GasUsed:       &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasUsed},
						Timestamp:     &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.Timestamp},
						ExtraData:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ExtraData),
						BaseFeePerGas: baseFeePerGasFromLE(block.Body.ExecutionPayload.BaseFeePerGasLE),
						BlockHash:     block.Body.ExecutionPayload.BlockHash.String(),
						Transactions:  getTransactions(block.Body.ExecutionPayload.Transactions),
					},
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}

func NewEventBlockFromCapella(block *capella.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_CAPELLA,
		Message: &v2.EventBlockV2_CapellaBlock{
			CapellaBlock: &v2.BeaconBlockCapellaV2{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyCapellaV2{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromPhase0(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromPhase0(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
					SyncAggregate: &v1.SyncAggregate{
						SyncCommitteeBits:      fmt.Sprintf("0x%x", block.Body.SyncAggregate.SyncCommitteeBits),
						SyncCommitteeSignature: block.Body.SyncAggregate.SyncCommitteeSignature.String(),
					},
					ExecutionPayload: &v1.ExecutionPayloadCapellaV2{
						ParentHash:    block.Body.ExecutionPayload.ParentHash.String(),
						FeeRecipient:  block.Body.ExecutionPayload.FeeRecipient.String(),
						StateRoot:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.StateRoot[:]),
						ReceiptsRoot:  fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ReceiptsRoot[:]),
						LogsBloom:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.LogsBloom[:]),
						PrevRandao:    fmt.Sprintf("0x%x", block.Body.ExecutionPayload.PrevRandao[:]),
						BlockNumber:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlockNumber},
						GasLimit:      &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasLimit},
						GasUsed:       &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasUsed},
						Timestamp:     &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.Timestamp},
						ExtraData:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ExtraData),
						BaseFeePerGas: baseFeePerGasFromLE(block.Body.ExecutionPayload.BaseFeePerGasLE),
						BlockHash:     block.Body.ExecutionPayload.BlockHash.String(),
						Transactions:  getTransactions(block.Body.ExecutionPayload.Transactions),
						Withdrawals:   v1.NewWithdrawalsFromCapella(block.Body.ExecutionPayload.Withdrawals),
					},
					BlsToExecutionChanges: v2.NewBLSToExecutionChangesFromCapella(block.Body.BLSToExecutionChanges),
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}

func NewEventBlockFromDeneb(block *deneb.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	kzgCommitments := make([]string, 0)

	for _, commitment := range block.Body.BlobKZGCommitments {
		kzgCommitments = append(kzgCommitments, commitment.String())
	}

	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_DENEB,
		Message: &v2.EventBlockV2_DenebBlock{
			DenebBlock: &v2.BeaconBlockDeneb{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyDeneb{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromPhase0(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromPhase0(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
					SyncAggregate: &v1.SyncAggregate{
						SyncCommitteeBits:      fmt.Sprintf("0x%x", block.Body.SyncAggregate.SyncCommitteeBits),
						SyncCommitteeSignature: block.Body.SyncAggregate.SyncCommitteeSignature.String(),
					},
					ExecutionPayload: &v1.ExecutionPayloadDeneb{
						ParentHash:    block.Body.ExecutionPayload.ParentHash.String(),
						FeeRecipient:  block.Body.ExecutionPayload.FeeRecipient.String(),
						StateRoot:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.StateRoot[:]),
						ReceiptsRoot:  fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ReceiptsRoot[:]),
						LogsBloom:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.LogsBloom[:]),
						PrevRandao:    fmt.Sprintf("0x%x", block.Body.ExecutionPayload.PrevRandao[:]),
						BlockNumber:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlockNumber},
						GasLimit:      &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasLimit},
						GasUsed:       &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasUsed},
						Timestamp:     &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.Timestamp},
						ExtraData:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ExtraData),
						BaseFeePerGas: block.Body.ExecutionPayload.BaseFeePerGas.String(),
						BlockHash:     block.Body.ExecutionPayload.BlockHash.String(),
						Transactions:  getTransactions(block.Body.ExecutionPayload.Transactions),
						Withdrawals:   v1.NewWithdrawalsFromCapella(block.Body.ExecutionPayload.Withdrawals),
						BlobGasUsed:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlobGasUsed},
						ExcessBlobGas: &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.ExcessBlobGas},
					},
					BlsToExecutionChanges: v2.NewBLSToExecutionChangesFromCapella(block.Body.BLSToExecutionChanges),
					BlobKzgCommitments:    kzgCommitments,
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}

func getTransactions(data []bellatrix.Transaction) []string {
	transactions := make([]string, 0)

	for _, tx := range data {
		transactions = append(transactions, fmt.Sprintf("0x%x", tx))
	}

	return transactions
}

func NewEventBlockFromElectra(block *electra.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	kzgCommitments := []string{}

	for _, commitment := range block.Body.BlobKZGCommitments {
		kzgCommitments = append(kzgCommitments, commitment.String())
	}

	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_ELECTRA,
		Message: &v2.EventBlockV2_ElectraBlock{
			ElectraBlock: &v2.BeaconBlockElectra{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyElectra{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromElectra(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromElectra(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
					SyncAggregate: &v1.SyncAggregate{
						SyncCommitteeBits:      fmt.Sprintf("0x%x", block.Body.SyncAggregate.SyncCommitteeBits),
						SyncCommitteeSignature: block.Body.SyncAggregate.SyncCommitteeSignature.String(),
					},
					ExecutionPayload: &v1.ExecutionPayloadElectra{
						ParentHash:    block.Body.ExecutionPayload.ParentHash.String(),
						FeeRecipient:  block.Body.ExecutionPayload.FeeRecipient.String(),
						StateRoot:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.StateRoot[:]),
						ReceiptsRoot:  fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ReceiptsRoot[:]),
						LogsBloom:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.LogsBloom[:]),
						PrevRandao:    fmt.Sprintf("0x%x", block.Body.ExecutionPayload.PrevRandao[:]),
						BlockNumber:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlockNumber},
						GasLimit:      &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasLimit},
						GasUsed:       &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasUsed},
						Timestamp:     &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.Timestamp},
						ExtraData:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ExtraData),
						BaseFeePerGas: block.Body.ExecutionPayload.BaseFeePerGas.String(),
						BlockHash:     block.Body.ExecutionPayload.BlockHash.String(),
						Transactions:  getTransactions(block.Body.ExecutionPayload.Transactions),
						Withdrawals:   v1.NewWithdrawalsFromCapella(block.Body.ExecutionPayload.Withdrawals),
						BlobGasUsed:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlobGasUsed},
						ExcessBlobGas: &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.ExcessBlobGas},
					},
					BlsToExecutionChanges: v2.NewBLSToExecutionChangesFromCapella(block.Body.BLSToExecutionChanges),
					BlobKzgCommitments:    kzgCommitments,
					ExecutionRequests:     v1.NewElectraExecutionRequestsFromElectra(block.Body.ExecutionRequests),
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}

// NewEventBlockFromGloas creates an EventBlockV2 from a Gloas (EIP-7732 + EIP-7928) beacon block.
//
// Under EIP-7732 the block body no longer carries an inline ExecutionPayload,
// BlobKZGCommitments or ExecutionRequests:
//   - ExecutionPayload  → arrives separately in an ExecutionPayloadEnvelope (sourced in cannon).
//   - BlobKZGCommitments → carried inside SignedExecutionPayloadBid.
//   - ExecutionRequests → moves into ExecutionPayloadEnvelope.ExecutionRequests.
func NewEventBlockFromGloas(block *gloas.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_GLOAS,
		Message: &v2.EventBlockV2_GloasBlock{
			GloasBlock: &v2.BeaconBlockGloas{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyGloas{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromGloas(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromGloas(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
					SyncAggregate: &v1.SyncAggregate{
						SyncCommitteeBits:      fmt.Sprintf("0x%x", block.Body.SyncAggregate.SyncCommitteeBits),
						SyncCommitteeSignature: block.Body.SyncAggregate.SyncCommitteeSignature.String(),
					},
					BlsToExecutionChanges:     v2.NewBLSToExecutionChangesFromCapella(block.Body.BLSToExecutionChanges),
					SignedExecutionPayloadBid: v1.NewSignedExecutionPayloadBidFromGloas(block.Body.SignedExecutionPayloadBid),
					PayloadAttestations:       v1.NewPayloadAttestationsFromGloas(block.Body.PayloadAttestations),
					ParentExecutionRequests:   v1.NewGloasExecutionRequestsFromGloas(block.Body.ParentExecutionRequests),
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}

func NewEventBlockFromPQ(block *pq.BeaconBlock, signature *pq.XMSSSignature) *v2.EventBlockV2 {
	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_PQ,
		Message: &v2.EventBlockV2_PqBlock{
			PqBlock: &v2.BeaconBlockPq{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyPq{
					RandaoReveal: v2.VRFProofToString(&block.Body.VRFReveal),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:                  fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings:         v2.NewProposerSlashingsFromPQ(block.Body.XMSSProposerSlashings),
					AttesterSlashings:         v2.NewAttesterSlashingsFromPQ(block.Body.AttesterSlashings),
					Attestations:              v2.NewAttestationsFromPQ(block.Body.Attestations),
					Deposits:                  v1.NewDepositsFromPhase0(block.Body.Deposits),
					SignedExecutionPayloadBid: v2.NewSignedExecutionPayloadBidFromPQ(block.Body.SignedExecutionPayloadBid),
					ParentExecutionRequests:   v2.NewExecutionRequestsFromPQ(block.Body.ParentExecutionRequests),
					Proof:                     fmt.Sprintf("%#x", block.Body.AttestationProof),
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = fmt.Sprintf("%#x", signature[:])
	}

	return event
}

// Note: Fulu and electra blocks are identical.
func NewEventBlockFromFulu(block *electra.BeaconBlock, signature *phase0.BLSSignature) *v2.EventBlockV2 {
	kzgCommitments := []string{}

	for _, commitment := range block.Body.BlobKZGCommitments {
		kzgCommitments = append(kzgCommitments, commitment.String())
	}

	event := &v2.EventBlockV2{
		Version: v2.BlockVersion_FULU,
		Message: &v2.EventBlockV2_FuluBlock{
			FuluBlock: &v2.BeaconBlockFulu{
				Slot:          &wrapperspb.UInt64Value{Value: uint64(block.Slot)},
				ProposerIndex: &wrapperspb.UInt64Value{Value: uint64(block.ProposerIndex)},
				ParentRoot:    block.ParentRoot.String(),
				StateRoot:     block.StateRoot.String(),
				Body: &v2.BeaconBlockBodyFulu{
					RandaoReveal: block.Body.RANDAOReveal.String(),
					Eth1Data: &v1.Eth1Data{
						DepositRoot:  block.Body.ETH1Data.DepositRoot.String(),
						DepositCount: block.Body.ETH1Data.DepositCount,
						BlockHash:    fmt.Sprintf("0x%x", block.Body.ETH1Data.BlockHash),
					},
					Graffiti:          fmt.Sprintf("0x%x", block.Body.Graffiti[:]),
					ProposerSlashings: v1.NewProposerSlashingsFromPhase0(block.Body.ProposerSlashings),
					AttesterSlashings: v1.NewAttesterSlashingsFromElectra(block.Body.AttesterSlashings),
					Attestations:      v1.NewAttestationsFromElectra(block.Body.Attestations),
					Deposits:          v1.NewDepositsFromPhase0(block.Body.Deposits),
					VoluntaryExits:    v1.NewSignedVoluntaryExitsFromPhase0(block.Body.VoluntaryExits),
					SyncAggregate: &v1.SyncAggregate{
						SyncCommitteeBits:      fmt.Sprintf("0x%x", block.Body.SyncAggregate.SyncCommitteeBits),
						SyncCommitteeSignature: block.Body.SyncAggregate.SyncCommitteeSignature.String(),
					},
					ExecutionPayload: &v1.ExecutionPayloadElectra{
						ParentHash:    block.Body.ExecutionPayload.ParentHash.String(),
						FeeRecipient:  block.Body.ExecutionPayload.FeeRecipient.String(),
						StateRoot:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.StateRoot[:]),
						ReceiptsRoot:  fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ReceiptsRoot[:]),
						LogsBloom:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.LogsBloom[:]),
						PrevRandao:    fmt.Sprintf("0x%x", block.Body.ExecutionPayload.PrevRandao[:]),
						BlockNumber:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlockNumber},
						GasLimit:      &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasLimit},
						GasUsed:       &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.GasUsed},
						Timestamp:     &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.Timestamp},
						ExtraData:     fmt.Sprintf("0x%x", block.Body.ExecutionPayload.ExtraData),
						BaseFeePerGas: block.Body.ExecutionPayload.BaseFeePerGas.String(),
						BlockHash:     block.Body.ExecutionPayload.BlockHash.String(),
						Transactions:  getTransactions(block.Body.ExecutionPayload.Transactions),
						Withdrawals:   v1.NewWithdrawalsFromCapella(block.Body.ExecutionPayload.Withdrawals),
						BlobGasUsed:   &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.BlobGasUsed},
						ExcessBlobGas: &wrapperspb.UInt64Value{Value: block.Body.ExecutionPayload.ExcessBlobGas},
					},
					BlsToExecutionChanges: v2.NewBLSToExecutionChangesFromCapella(block.Body.BLSToExecutionChanges),
					BlobKzgCommitments:    kzgCommitments,
					ExecutionRequests:     v1.NewElectraExecutionRequestsFromElectra(block.Body.ExecutionRequests),
				},
			},
		},
	}

	if signature != nil && !signature.IsZero() {
		event.Signature = signature.String()
	}

	return event
}
