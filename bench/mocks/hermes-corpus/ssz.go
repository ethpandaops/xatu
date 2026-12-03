package main

import (
	"math/rand/v2"

	"github.com/OffchainLabs/go-bitfield"
	"github.com/OffchainLabs/prysm/v7/consensus-types/primitives"
	enginev1 "github.com/OffchainLabs/prysm/v7/proto/engine/v1"
	eth "github.com/OffchainLabs/prysm/v7/proto/prysm/v1alpha1"
)

type builder struct {
	r *rand.Rand
}

func (b *builder) bytes(n int) []byte {
	out := make([]byte, n)
	for i := range out {
		out[i] = byte(b.r.UintN(256))
	}

	return out
}

func (b *builder) list(count, size int) [][]byte {
	out := make([][]byte, count)
	for i := range out {
		out[i] = b.bytes(size)
	}

	return out
}

func (b *builder) checkpoint(epoch uint64) *eth.Checkpoint {
	return &eth.Checkpoint{Epoch: primitives.Epoch(epoch), Root: b.bytes(32)}
}

func (b *builder) attestationData(slot, index uint64, head []byte) *eth.AttestationData {
	epoch := slot / 32

	return &eth.AttestationData{
		Slot:            primitives.Slot(slot),
		CommitteeIndex:  primitives.CommitteeIndex(index),
		BeaconBlockRoot: head,
		Source:          b.checkpoint(epoch - 1),
		Target:          b.checkpoint(epoch),
	}
}

func (b *builder) bitlist(n uint64, set int) bitfield.Bitlist {
	bl := bitfield.NewBitlist(n)
	for range set {
		bl.SetBitAt(b.r.Uint64N(n), true)
	}

	return bl
}

func (b *builder) header(slot uint64) *eth.SignedBeaconBlockHeader {
	return &eth.SignedBeaconBlockHeader{
		Header: &eth.BeaconBlockHeader{
			Slot:          primitives.Slot(slot),
			ProposerIndex: primitives.ValidatorIndex(b.r.Uint64N(1_000_000)),
			ParentRoot:    b.bytes(32),
			StateRoot:     b.bytes(32),
			BodyRoot:      b.bytes(32),
		},
		Signature: b.bytes(96),
	}
}

func (b *builder) eth1() *eth.Eth1Data {
	return &eth.Eth1Data{DepositRoot: b.bytes(32), DepositCount: b.r.Uint64N(2_000_000), BlockHash: b.bytes(32)}
}

func (b *builder) syncAggregate() *eth.SyncAggregate {
	bits := bitfield.NewBitvector512()
	for i := range uint64(512) {
		if b.r.IntN(10) < 9 {
			bits.SetBitAt(i, true)
		}
	}

	return &eth.SyncAggregate{SyncCommitteeBits: bits, SyncCommitteeSignature: b.bytes(96)}
}

func (b *builder) deposits(full bool) []*eth.Deposit {
	if !full {
		return []*eth.Deposit{}
	}

	return []*eth.Deposit{{
		Proof: b.list(33, 32),
		Data: &eth.Deposit_Data{
			PublicKey:             b.bytes(48),
			WithdrawalCredentials: b.bytes(32),
			Amount:                32_000_000_000,
			Signature:             b.bytes(96),
		},
	}}
}

func (b *builder) exits(full bool) []*eth.SignedVoluntaryExit {
	if !full {
		return []*eth.SignedVoluntaryExit{}
	}

	return []*eth.SignedVoluntaryExit{{
		Exit:      &eth.VoluntaryExit{Epoch: 1000, ValidatorIndex: primitives.ValidatorIndex(b.r.Uint64N(1_000_000))},
		Signature: b.bytes(96),
	}}
}

func (b *builder) proposerSlashings(full bool, slot uint64) []*eth.ProposerSlashing {
	if !full {
		return []*eth.ProposerSlashing{}
	}

	return []*eth.ProposerSlashing{{Header_1: b.header(slot - 3), Header_2: b.header(slot - 3)}}
}

func (b *builder) indices(n int) []uint64 {
	out := make([]uint64, n)
	for i := range out {
		out[i] = b.r.Uint64N(1_000_000)
	}

	return out
}

func (b *builder) attesterSlashings(full bool, slot uint64) []*eth.AttesterSlashing {
	if !full {
		return []*eth.AttesterSlashing{}
	}

	ia := func() *eth.IndexedAttestation {
		return &eth.IndexedAttestation{AttestingIndices: b.indices(3), Data: b.attestationData(slot-5, 1, b.bytes(32)), Signature: b.bytes(96)}
	}

	return []*eth.AttesterSlashing{{Attestation_1: ia(), Attestation_2: ia()}}
}

func (b *builder) attesterSlashingsElectra(full bool, slot uint64) []*eth.AttesterSlashingElectra {
	if !full {
		return []*eth.AttesterSlashingElectra{}
	}

	ia := func() *eth.IndexedAttestationElectra {
		return &eth.IndexedAttestationElectra{AttestingIndices: b.indices(5), Data: b.attestationData(slot-5, 0, b.bytes(32)), Signature: b.bytes(96)}
	}

	return []*eth.AttesterSlashingElectra{{Attestation_1: ia(), Attestation_2: ia()}}
}

func (b *builder) attesterSlashingsGloas(full bool, slot uint64) []*eth.AttesterSlashingGloas {
	if !full {
		return []*eth.AttesterSlashingGloas{}
	}

	ia := func() *eth.IndexedAttestationGloas {
		return &eth.IndexedAttestationGloas{AttestingIndices: b.indices(5), Data: b.attestationData(slot-5, 0, b.bytes(32)), Signature: b.bytes(96)}
	}

	return []*eth.AttesterSlashingGloas{{Attestation_1: ia(), Attestation_2: ia()}}
}

func (b *builder) blsChanges(full bool) []*eth.SignedBLSToExecutionChange {
	if !full {
		return []*eth.SignedBLSToExecutionChange{}
	}

	return []*eth.SignedBLSToExecutionChange{{
		Message: &eth.BLSToExecutionChange{
			ValidatorIndex:     primitives.ValidatorIndex(b.r.Uint64N(1_000_000)),
			FromBlsPubkey:      b.bytes(48),
			ToExecutionAddress: b.bytes(20),
		},
		Signature: b.bytes(96),
	}}
}

func (b *builder) phase0Attestations(slot uint64, n int) []*eth.Attestation {
	out := make([]*eth.Attestation, n)
	for i := range out {
		out[i] = &eth.Attestation{
			AggregationBits: b.bitlist(480, 300),
			Data:            b.attestationData(slot-1, uint64(i%64), b.bytes(32)),
			Signature:       b.bytes(96),
		}
	}

	return out
}

func (b *builder) committeeBits(set int) bitfield.Bitvector64 {
	bits := bitfield.NewBitvector64()
	for range set {
		bits.SetBitAt(b.r.Uint64N(64), true)
	}

	return bits
}

func (b *builder) electraAttestations(slot uint64, n int) []*eth.AttestationElectra {
	out := make([]*eth.AttestationElectra, n)
	for i := range out {
		committees := 8 + b.r.IntN(56)
		out[i] = &eth.AttestationElectra{
			AggregationBits: b.bitlist(uint64(committees*480), committees*400),
			Data:            b.attestationData(slot-1, 0, b.bytes(32)),
			Signature:       b.bytes(96),
			CommitteeBits:   b.committeeBits(committees),
		}
	}

	return out
}

func (b *builder) gloasAttestations(slot uint64, n int) []*eth.AttestationGloas {
	out := make([]*eth.AttestationGloas, n)
	for i := range out {
		committees := 8 + b.r.IntN(56)
		out[i] = &eth.AttestationGloas{
			AggregationBits: b.bitlist(uint64(committees*480), committees*400),
			Data:            b.attestationData(slot-1, 0, b.bytes(32)),
			Signature:       b.bytes(96),
			CommitteeBits:   b.committeeBits(committees),
		}
	}

	return out
}

func (b *builder) transactions(n int) [][]byte {
	out := make([][]byte, n)
	for i := range out {
		out[i] = b.bytes(100 + b.r.IntN(500))
	}

	return out
}

func (b *builder) withdrawals() []*enginev1.Withdrawal {
	out := make([]*enginev1.Withdrawal, 16)
	for i := range out {
		out[i] = &enginev1.Withdrawal{
			Index:          b.r.Uint64(),
			ValidatorIndex: primitives.ValidatorIndex(b.r.Uint64N(1_000_000)),
			Address:        b.bytes(20),
			Amount:         b.r.Uint64N(100_000_000),
		}
	}

	return out
}

func (b *builder) bellatrixPayload(txs int) *enginev1.ExecutionPayload {
	return &enginev1.ExecutionPayload{
		ParentHash: b.bytes(32), FeeRecipient: b.bytes(20), StateRoot: b.bytes(32), ReceiptsRoot: b.bytes(32),
		LogsBloom: b.bytes(256), PrevRandao: b.bytes(32), BlockNumber: b.r.Uint64N(30_000_000), GasLimit: 60_000_000,
		GasUsed: b.r.Uint64N(60_000_000), Timestamp: b.r.Uint64N(2_000_000_000), ExtraData: b.bytes(12),
		BaseFeePerGas: b.bytes(32), BlockHash: b.bytes(32), Transactions: b.transactions(txs),
	}
}

func (b *builder) capellaPayload(txs int) *enginev1.ExecutionPayloadCapella {
	p := b.bellatrixPayload(txs)

	return &enginev1.ExecutionPayloadCapella{
		ParentHash: p.ParentHash, FeeRecipient: p.FeeRecipient, StateRoot: p.StateRoot, ReceiptsRoot: p.ReceiptsRoot,
		LogsBloom: p.LogsBloom, PrevRandao: p.PrevRandao, BlockNumber: p.BlockNumber, GasLimit: p.GasLimit,
		GasUsed: p.GasUsed, Timestamp: p.Timestamp, ExtraData: p.ExtraData, BaseFeePerGas: p.BaseFeePerGas,
		BlockHash: p.BlockHash, Transactions: p.Transactions, Withdrawals: b.withdrawals(),
	}
}

func (b *builder) denebPayload(txs int) *enginev1.ExecutionPayloadDeneb {
	p := b.capellaPayload(txs)

	return &enginev1.ExecutionPayloadDeneb{
		ParentHash: p.ParentHash, FeeRecipient: p.FeeRecipient, StateRoot: p.StateRoot, ReceiptsRoot: p.ReceiptsRoot,
		LogsBloom: p.LogsBloom, PrevRandao: p.PrevRandao, BlockNumber: p.BlockNumber, GasLimit: p.GasLimit,
		GasUsed: p.GasUsed, Timestamp: p.Timestamp, ExtraData: p.ExtraData, BaseFeePerGas: p.BaseFeePerGas,
		BlockHash: p.BlockHash, Transactions: p.Transactions, Withdrawals: p.Withdrawals,
		BlobGasUsed: b.r.Uint64N(1_000_000), ExcessBlobGas: b.r.Uint64N(1_000_000),
	}
}

func (b *builder) gloasPayload(slot uint64, txs int) *enginev1.ExecutionPayloadGloas {
	p := b.denebPayload(txs)

	return &enginev1.ExecutionPayloadGloas{
		ParentHash: p.ParentHash, FeeRecipient: p.FeeRecipient, StateRoot: p.StateRoot, ReceiptsRoot: p.ReceiptsRoot,
		LogsBloom: p.LogsBloom, PrevRandao: p.PrevRandao, BlockNumber: p.BlockNumber, GasLimit: p.GasLimit,
		GasUsed: p.GasUsed, Timestamp: p.Timestamp, ExtraData: p.ExtraData, BaseFeePerGas: p.BaseFeePerGas,
		BlockHash: p.BlockHash, Transactions: p.Transactions, Withdrawals: p.Withdrawals,
		BlobGasUsed: p.BlobGasUsed, ExcessBlobGas: p.ExcessBlobGas, BlockAccessList: b.bytes(64),
		SlotNumber: primitives.Slot(slot),
	}
}

func (b *builder) executionRequests(full bool) *enginev1.ExecutionRequests {
	r := &enginev1.ExecutionRequests{
		Deposits:       []*enginev1.DepositRequest{},
		Withdrawals:    []*enginev1.WithdrawalRequest{},
		Consolidations: []*enginev1.ConsolidationRequest{},
	}
	if full {
		r.Deposits = append(r.Deposits, &enginev1.DepositRequest{Pubkey: b.bytes(48), WithdrawalCredentials: b.bytes(32), Amount: 32_000_000_000, Signature: b.bytes(96), Index: 7})
		r.Withdrawals = append(r.Withdrawals, &enginev1.WithdrawalRequest{SourceAddress: b.bytes(20), ValidatorPubkey: b.bytes(48), Amount: 5})
		r.Consolidations = append(r.Consolidations, &enginev1.ConsolidationRequest{SourceAddress: b.bytes(20), SourcePubkey: b.bytes(48), TargetPubkey: b.bytes(48)})
	}

	return r
}

func (b *builder) executionRequestsGloas(full bool) *enginev1.ExecutionRequestsGloas {
	e := b.executionRequests(full)
	r := &enginev1.ExecutionRequestsGloas{
		Deposits: e.Deposits, Withdrawals: e.Withdrawals, Consolidations: e.Consolidations,
		BuilderDeposits: []*enginev1.BuilderDepositRequest{},
		BuilderExits:    []*enginev1.BuilderExitRequest{},
	}
	if full {
		r.BuilderDeposits = append(r.BuilderDeposits, &enginev1.BuilderDepositRequest{Pubkey: b.bytes(48), WithdrawalCredentials: b.bytes(32), Amount: 9, Signature: b.bytes(96)})
		r.BuilderExits = append(r.BuilderExits, &enginev1.BuilderExitRequest{SourceAddress: b.bytes(20), Pubkey: b.bytes(48)})
	}

	return r
}

type blockShape struct {
	slot     uint64
	proposer uint64
	full     bool
	txs      int
	blobs    int
}

func (s blockShape) header(b *builder) (primitives.Slot, primitives.ValidatorIndex, []byte, []byte) {
	return primitives.Slot(s.slot), primitives.ValidatorIndex(s.proposer), b.bytes(32), b.bytes(32)
}

func (b *builder) phase0Block(s blockShape) *eth.SignedBeaconBlock {
	slot, proposer, parent, state := s.header(b)

	return &eth.SignedBeaconBlock{Block: &eth.BeaconBlock{
		Slot: slot, ProposerIndex: proposer, ParentRoot: parent, StateRoot: state,
		Body: &eth.BeaconBlockBody{
			RandaoReveal: b.bytes(96), Eth1Data: b.eth1(), Graffiti: b.bytes(32),
			ProposerSlashings: b.proposerSlashings(s.full, s.slot), AttesterSlashings: b.attesterSlashings(s.full, s.slot),
			Attestations: b.phase0Attestations(s.slot, 4), Deposits: b.deposits(s.full), VoluntaryExits: b.exits(s.full),
		},
	}, Signature: b.bytes(96)}
}

func (b *builder) altairBlock(s blockShape) *eth.SignedBeaconBlockAltair {
	slot, proposer, parent, state := s.header(b)

	return &eth.SignedBeaconBlockAltair{Block: &eth.BeaconBlockAltair{
		Slot: slot, ProposerIndex: proposer, ParentRoot: parent, StateRoot: state,
		Body: &eth.BeaconBlockBodyAltair{
			RandaoReveal: b.bytes(96), Eth1Data: b.eth1(), Graffiti: b.bytes(32),
			ProposerSlashings: b.proposerSlashings(s.full, s.slot), AttesterSlashings: b.attesterSlashings(s.full, s.slot),
			Attestations: b.phase0Attestations(s.slot, 4), Deposits: b.deposits(s.full), VoluntaryExits: b.exits(s.full),
			SyncAggregate: b.syncAggregate(),
		},
	}, Signature: b.bytes(96)}
}

func (b *builder) bellatrixBlock(s blockShape) *eth.SignedBeaconBlockBellatrix {
	slot, proposer, parent, state := s.header(b)

	return &eth.SignedBeaconBlockBellatrix{Block: &eth.BeaconBlockBellatrix{
		Slot: slot, ProposerIndex: proposer, ParentRoot: parent, StateRoot: state,
		Body: &eth.BeaconBlockBodyBellatrix{
			RandaoReveal: b.bytes(96), Eth1Data: b.eth1(), Graffiti: b.bytes(32),
			ProposerSlashings: b.proposerSlashings(s.full, s.slot), AttesterSlashings: b.attesterSlashings(s.full, s.slot),
			Attestations: b.phase0Attestations(s.slot, 4), Deposits: b.deposits(s.full), VoluntaryExits: b.exits(s.full),
			SyncAggregate: b.syncAggregate(), ExecutionPayload: b.bellatrixPayload(s.txs),
		},
	}, Signature: b.bytes(96)}
}

func (b *builder) capellaBlock(s blockShape) *eth.SignedBeaconBlockCapella {
	slot, proposer, parent, state := s.header(b)

	return &eth.SignedBeaconBlockCapella{Block: &eth.BeaconBlockCapella{
		Slot: slot, ProposerIndex: proposer, ParentRoot: parent, StateRoot: state,
		Body: &eth.BeaconBlockBodyCapella{
			RandaoReveal: b.bytes(96), Eth1Data: b.eth1(), Graffiti: b.bytes(32),
			ProposerSlashings: b.proposerSlashings(s.full, s.slot), AttesterSlashings: b.attesterSlashings(s.full, s.slot),
			Attestations: b.phase0Attestations(s.slot, 4), Deposits: b.deposits(s.full), VoluntaryExits: b.exits(s.full),
			SyncAggregate: b.syncAggregate(), ExecutionPayload: b.capellaPayload(s.txs), BlsToExecutionChanges: b.blsChanges(s.full),
		},
	}, Signature: b.bytes(96)}
}

func (b *builder) denebBlock(s blockShape) *eth.SignedBeaconBlockDeneb {
	slot, proposer, parent, state := s.header(b)

	return &eth.SignedBeaconBlockDeneb{Block: &eth.BeaconBlockDeneb{
		Slot: slot, ProposerIndex: proposer, ParentRoot: parent, StateRoot: state,
		Body: &eth.BeaconBlockBodyDeneb{
			RandaoReveal: b.bytes(96), Eth1Data: b.eth1(), Graffiti: b.bytes(32),
			ProposerSlashings: b.proposerSlashings(s.full, s.slot), AttesterSlashings: b.attesterSlashings(s.full, s.slot),
			Attestations: b.phase0Attestations(s.slot, 4), Deposits: b.deposits(s.full), VoluntaryExits: b.exits(s.full),
			SyncAggregate: b.syncAggregate(), ExecutionPayload: b.denebPayload(s.txs), BlsToExecutionChanges: b.blsChanges(s.full),
			BlobKzgCommitments: b.list(s.blobs, 48),
		},
	}, Signature: b.bytes(96)}
}

func (b *builder) electraBlockMessage(s blockShape) *eth.BeaconBlockElectra {
	slot, proposer, parent, state := s.header(b)

	return &eth.BeaconBlockElectra{
		Slot: slot, ProposerIndex: proposer, ParentRoot: parent, StateRoot: state,
		Body: &eth.BeaconBlockBodyElectra{
			RandaoReveal: b.bytes(96), Eth1Data: b.eth1(), Graffiti: b.bytes(32),
			ProposerSlashings: b.proposerSlashings(s.full, s.slot), AttesterSlashings: b.attesterSlashingsElectra(s.full, s.slot),
			Attestations: b.electraAttestations(s.slot, 8), Deposits: b.deposits(s.full), VoluntaryExits: b.exits(s.full),
			SyncAggregate: b.syncAggregate(), ExecutionPayload: b.denebPayload(s.txs), BlsToExecutionChanges: b.blsChanges(s.full),
			BlobKzgCommitments: b.list(s.blobs, 48), ExecutionRequests: b.executionRequests(s.full),
		},
	}
}

func (b *builder) electraBlock(s blockShape) *eth.SignedBeaconBlockElectra {
	return &eth.SignedBeaconBlockElectra{Block: b.electraBlockMessage(s), Signature: b.bytes(96)}
}

func (b *builder) fuluBlock(s blockShape) *eth.SignedBeaconBlockFulu {
	return &eth.SignedBeaconBlockFulu{Block: b.electraBlockMessage(s), Signature: b.bytes(96)}
}

func (b *builder) bid(slot uint64, blobs int) *eth.SignedExecutionPayloadBid {
	return &eth.SignedExecutionPayloadBid{
		Message: &eth.ExecutionPayloadBid{
			ParentBlockHash: b.bytes(32), ParentBlockRoot: b.bytes(32), BlockHash: b.bytes(32), PrevRandao: b.bytes(32),
			FeeRecipient: b.bytes(20), GasLimit: 60_000_000, BuilderIndex: primitives.BuilderIndex(b.r.Uint64N(1000)),
			Slot: primitives.Slot(slot), Value: primitives.Gwei(b.r.Uint64N(1e9)), ExecutionPayment: primitives.Gwei(b.r.Uint64N(1e8)),
			BlobKzgCommitments: b.list(blobs, 48), ExecutionRequestsRoot: b.bytes(32),
		},
		Signature: b.bytes(96),
	}
}

func (b *builder) payloadAttestationData(slot uint64) *eth.PayloadAttestationData {
	return &eth.PayloadAttestationData{
		BeaconBlockRoot: b.bytes(32), Slot: primitives.Slot(slot), PayloadPresent: b.r.IntN(2) == 0, BlobDataAvailable: b.r.IntN(2) == 0,
	}
}

func (b *builder) gloasBlock(s blockShape) *eth.SignedBeaconBlockGloas {
	slot, proposer, parent, state := s.header(b)
	bits := bitfield.NewBitvector512()
	bits.SetBitAt(3, true)

	return &eth.SignedBeaconBlockGloas{Block: &eth.BeaconBlockGloas{
		Slot: slot, ProposerIndex: proposer, ParentRoot: parent, StateRoot: state,
		Body: &eth.BeaconBlockBodyGloas{
			RandaoReveal: b.bytes(96), Eth1Data: b.eth1(), Graffiti: b.bytes(32),
			ProposerSlashings: b.proposerSlashings(s.full, s.slot), AttesterSlashings: b.attesterSlashingsGloas(s.full, s.slot),
			Attestations: b.gloasAttestations(s.slot, 8), Deposits: b.deposits(s.full), VoluntaryExits: b.exits(s.full),
			SyncAggregate: b.syncAggregate(), BlsToExecutionChanges: b.blsChanges(s.full),
			SignedExecutionPayloadBid: b.bid(s.slot, s.blobs),
			PayloadAttestations:       []*eth.PayloadAttestation{{AggregationBits: bits, Data: b.payloadAttestationData(s.slot - 1), Signature: b.bytes(96)}},
			ParentExecutionRequests:   b.executionRequestsGloas(s.full),
		},
	}, Signature: b.bytes(96)}
}

func (b *builder) blockHeaderFor(slot, proposer uint64) *eth.SignedBeaconBlockHeader {
	h := b.header(slot)
	h.Header.ProposerIndex = primitives.ValidatorIndex(proposer)

	return h
}

func (b *builder) dataColumnSidecar(index uint64, header *eth.SignedBeaconBlockHeader, blobs int) *eth.DataColumnSidecar {
	return &eth.DataColumnSidecar{
		Index:                        index,
		Column:                       b.list(blobs, 2048),
		KzgCommitments:               b.list(blobs, 48),
		KzgProofs:                    b.list(blobs, 48),
		SignedBlockHeader:            header,
		KzgCommitmentsInclusionProof: b.list(4, 32),
	}
}

func (b *builder) dataColumnSidecarGloas(index, slot uint64, root []byte, blobs int) *eth.DataColumnSidecarGloas {
	return &eth.DataColumnSidecarGloas{
		Index: index, Column: b.list(blobs, 2048), KzgProofs: b.list(blobs, 48), Slot: primitives.Slot(slot), BeaconBlockRoot: root,
	}
}

func (b *builder) blobSidecar(index uint64, header *eth.SignedBeaconBlockHeader) *eth.BlobSidecar {
	return &eth.BlobSidecar{
		Index: index, Blob: b.bytes(131072), KzgCommitment: b.bytes(48), KzgProof: b.bytes(48),
		SignedBlockHeader: header, CommitmentInclusionProof: b.list(17, 32),
	}
}

func (b *builder) singleAttestation(slot, committee, attester uint64, head []byte) *eth.SingleAttestation {
	return &eth.SingleAttestation{
		CommitteeId:   primitives.CommitteeIndex(committee),
		AttesterIndex: primitives.ValidatorIndex(attester),
		Data:          b.attestationData(slot, 0, head),
		Signature:     b.bytes(96),
	}
}

func (b *builder) aggregateElectra(slot uint64, head []byte) *eth.SignedAggregateAttestationAndProofElectra {
	committee := b.r.Uint64N(64)
	bits := bitfield.NewBitvector64()
	bits.SetBitAt(committee, true)

	return &eth.SignedAggregateAttestationAndProofElectra{
		Message: &eth.AggregateAttestationAndProofElectra{
			AggregatorIndex: primitives.ValidatorIndex(b.r.Uint64N(1_000_000)),
			Aggregate: &eth.AttestationElectra{
				AggregationBits: b.bitlist(480, 300), Data: b.attestationData(slot, 0, head),
				Signature: b.bytes(96), CommitteeBits: bits,
			},
			SelectionProof: b.bytes(96),
		},
		Signature: b.bytes(96),
	}
}

func (b *builder) aggregateGloas(slot uint64, head []byte) *eth.SignedAggregateAttestationAndProofGloas {
	e := b.aggregateElectra(slot, head)
	a := e.Message.Aggregate

	return &eth.SignedAggregateAttestationAndProofGloas{
		Message: &eth.AggregateAttestationAndProofGloas{
			AggregatorIndex: e.Message.AggregatorIndex,
			Aggregate: &eth.AttestationGloas{
				AggregationBits: a.AggregationBits, Data: a.Data, Signature: a.Signature, CommitteeBits: a.CommitteeBits,
			},
			SelectionProof: e.Message.SelectionProof,
		},
		Signature: e.Signature,
	}
}

func (b *builder) aggregatePhase0(slot uint64, head []byte) *eth.SignedAggregateAttestationAndProof {
	return &eth.SignedAggregateAttestationAndProof{
		Message: &eth.AggregateAttestationAndProof{
			AggregatorIndex: primitives.ValidatorIndex(b.r.Uint64N(1_000_000)),
			Aggregate: &eth.Attestation{
				AggregationBits: b.bitlist(480, 300), Data: b.attestationData(slot, b.r.Uint64N(64), head), Signature: b.bytes(96),
			},
			SelectionProof: b.bytes(96),
		},
		Signature: b.bytes(96),
	}
}

func (b *builder) envelope(slot uint64) *eth.SignedExecutionPayloadEnvelope {
	return &eth.SignedExecutionPayloadEnvelope{
		Message: &eth.ExecutionPayloadEnvelope{
			Payload:               b.gloasPayload(slot, 50),
			ExecutionRequests:     b.executionRequestsGloas(true),
			BuilderIndex:          primitives.BuilderIndex(b.r.Uint64N(1000)),
			BeaconBlockRoot:       b.bytes(32),
			ParentBeaconBlockRoot: b.bytes(32),
		},
		Signature: b.bytes(96),
	}
}

func (b *builder) proposerPreferences(slot uint64) *eth.SignedProposerPreferences {
	return &eth.SignedProposerPreferences{
		Message: &eth.ProposerPreferences{
			DependentRoot: b.bytes(32), ProposalSlot: primitives.Slot(slot),
			ValidatorIndex: primitives.ValidatorIndex(b.r.Uint64N(1_000_000)), FeeRecipient: b.bytes(20), TargetGasLimit: 60_000_000,
		},
		Signature: b.bytes(96),
	}
}
