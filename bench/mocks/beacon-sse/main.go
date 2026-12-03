// Command beacon-sse is a mock beacon node for benchmarking the sentry.
package main

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"maps"
	"math"
	"math/rand/v2"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/OffchainLabs/go-bitfield"
	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/p2p/enode"
	"github.com/ethereum/go-ethereum/p2p/enr"
	"github.com/ethpandaops/go-eth2-client/spec/altair"
	"github.com/ethpandaops/go-eth2-client/spec/bellatrix"
	"github.com/ethpandaops/go-eth2-client/spec/capella"
	"github.com/ethpandaops/go-eth2-client/spec/deneb"
	"github.com/ethpandaops/go-eth2-client/spec/electra"
	"github.com/ethpandaops/go-eth2-client/spec/gloas"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/holiman/uint256"
	blst "github.com/supranational/blst/bindings/go"
)

const (
	mainnetGenesisTime     = 1606824023
	mainnetGenesisRoot     = "0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95"
	slotsPerEpoch          = 32
	committeesPerSlot      = 64
	nodeVersion            = "Lighthouse/v8.3.3-mock/x86_64-linux"
	blobsPerBlock          = 6
	transactionsPerBlock   = 150
	attestationsPerBlock   = 8
	syncCommitteeSize      = 512
	maxCachedEpochs        = 4
	maxCachedBlocks        = 4096
	subscriberChannelDepth = 8192
	signaturePoolSize      = 1024
)

var rateTopics = []string{
	"attestation", "single_attestation", "head", "block", "block_gossip", "blob_sidecar",
	"data_column_sidecar", "voluntary_exit", "contribution_and_proof", "chain_reorg",
	"finalized_checkpoint", "fast_confirmation", "execution_payload_bid", "proposer_preferences",
	"payload_attestation_message", "execution_payload", "execution_payload_gossip", "execution_payload_available",
}

type chain struct {
	genesis       time.Time
	slotDuration  time.Duration
	committeeSize uint64
	validators    uint64
	signatures    []string
	sigBytes      [][96]byte

	mu         sync.RWMutex
	blocks     map[phase0.Root][]byte
	blockOrder []phase0.Root
	fork       string
	slotRoots  map[uint64]phase0.Root
	committees map[uint64][]byte

	uniqueAttestations bool
}

func (c *chain) slotStart(slot uint64) time.Time {
	return c.genesis.Add(time.Duration(slot) * c.slotDuration)
}

func (c *chain) currentSlot() uint64 {
	d := time.Since(c.genesis)
	if d < 0 {
		return 0
	}

	return uint64(d / c.slotDuration)
}

func hashRoot(parts ...uint64) phase0.Root {
	buf := make([]byte, 8*len(parts))
	for i, p := range parts {
		binary.LittleEndian.PutUint64(buf[i*8:], p)
	}

	return sha256.Sum256(buf)
}

func blockHash(epoch uint64) []byte {
	r := hashRoot(4, epoch)

	return r[:]
}

func rootHex(r phase0.Root) string {
	return "0x" + hex.EncodeToString(r[:])
}

func (c *chain) slotRoot(slot uint64) phase0.Root {
	c.mu.RLock()
	r, ok := c.slotRoots[slot]
	c.mu.RUnlock()

	if ok {
		return r
	}

	return hashRoot(1, slot)
}

func (c *chain) epochBoundaryRoot(epoch uint64) phase0.Root {
	return c.slotRoot(epoch * slotsPerEpoch)
}

func (c *chain) member(epoch, slot, committee, pos uint64) uint64 {
	n := committeesPerSlot * slotsPerEpoch * c.committeeSize
	idx := ((slot%slotsPerEpoch)*committeesPerSlot+committee)*c.committeeSize + pos

	return (idx*7919 + epoch*104729) % n
}

func (c *chain) proposer(slot uint64) uint64 {
	h := hashRoot(2, slot)

	return binary.LittleEndian.Uint64(h[:8]) % c.validators
}

func pubkeyBytes(index uint64) phase0.BLSPubKey {
	h := sha256.Sum256(binary.LittleEndian.AppendUint64([]byte("pubkey"), index))

	var k phase0.BLSPubKey
	k[0] = 0xa0 | h[0]&0x1f
	copy(k[1:], h[1:])
	copy(k[32:], h[:16])

	return k
}

func pubkey(index uint64) string {
	k := pubkeyBytes(index)

	return "0x" + hex.EncodeToString(k[:])
}

func address(parts ...uint64) bellatrix.ExecutionAddress {
	r := hashRoot(parts...)

	var a bellatrix.ExecutionAddress
	copy(a[:], r[:20])

	return a
}

func (c *chain) committeesJSON(epoch uint64) []byte {
	c.mu.RLock()
	cached, ok := c.committees[epoch]
	c.mu.RUnlock()

	if ok {
		return cached
	}

	buf := make([]byte, 0, int(c.committeeSize)*committeesPerSlot*slotsPerEpoch*12)
	buf = append(buf, `{"execution_optimistic":false,"finalized":false,"data":[`...)

	for s := epoch * slotsPerEpoch; s < (epoch+1)*slotsPerEpoch; s++ {
		for ci := uint64(0); ci < committeesPerSlot; ci++ {
			if s != epoch*slotsPerEpoch || ci != 0 {
				buf = append(buf, ',')
			}

			buf = fmt.Appendf(buf, `{"index":"%d","slot":"%d","validators":[`, ci, s)
			for p := uint64(0); p < c.committeeSize; p++ {
				if p > 0 {
					buf = append(buf, ',')
				}

				buf = append(buf, '"')
				buf = strconv.AppendUint(buf, c.member(epoch, s, ci, p), 10)
				buf = append(buf, '"')
			}

			buf = append(buf, "]}"...)
		}
	}

	buf = append(buf, "]}"...)

	c.mu.Lock()
	c.committees[epoch] = buf

	for e := range c.committees {
		if e+maxCachedEpochs < epoch {
			delete(c.committees, e)
		}
	}
	c.mu.Unlock()

	return buf
}

func (c *chain) checkpointJSON(buf []byte, epoch uint64) []byte {
	return fmt.Appendf(buf, `{"epoch":"%d","root":"%s"}`, epoch, rootHex(c.epochBoundaryRoot(epoch)))
}

func (c *chain) attestationDataJSON(buf []byte, slot, index uint64) []byte {
	return c.attestationDataWithRoot(buf, slot, index, c.slotRoot(slot))
}

func (c *chain) eventAttestationData(buf []byte, slot, n uint64) []byte {
	root := c.slotRoot(slot)
	if c.uniqueAttestations {
		root = hashRoot(37, n)
	}

	return c.attestationDataWithRoot(buf, slot, 0, root)
}

func (c *chain) attestationDataWithRoot(buf []byte, slot, index uint64, root phase0.Root) []byte {
	epoch := slot / slotsPerEpoch
	buf = fmt.Appendf(buf, `{"slot":"%d","index":"%d","beacon_block_root":"%s","source":`, slot, index, rootHex(root))
	buf = c.checkpointJSON(buf, epoch-1)
	buf = append(buf, `,"target":`...)
	buf = c.checkpointJSON(buf, epoch)

	return append(buf, '}')
}

var forks = []string{"phase0", "altair", "bellatrix", "capella", "deneb", "electra", "fulu", "gloas"}

func forkIndex(name string) int {
	for i, f := range forks {
		if f == name {
			return i
		}
	}

	return -1
}

type builtBlock struct {
	root     phase0.Root
	body     []byte
	message  any
	envelope *gloas.ExecutionPayloadEnvelope
}

func hashTreeRoot(m interface{ HashTreeRoot() ([32]byte, error) }) phase0.Root {
	root, err := m.HashTreeRoot()
	if err != nil {
		log.Fatalf("block root: %v", err)
	}

	return root
}

func (c *chain) buildBlock(slot uint64, randao *phase0.BLSSignature) builtBlock {
	rng := rand.New(rand.NewPCG(slot, 42))
	fill := func(b []byte) {
		for i := range b {
			b[i] = byte(rng.Uint32())
		}
	}
	sig := func(i uint64) phase0.BLSSignature {
		return c.sigBytes[i%uint64(len(c.sigBytes))]
	}
	epoch := slot / slotsPerEpoch

	attestations := make([]*electra.Attestation, 0, attestationsPerBlock)
	for i := uint64(0); i < attestationsPerBlock; i++ {
		bits := bitfield.NewBitlist(c.committeeSize * 2)
		for b := uint64(0); b < c.committeeSize*2; b += 1 + uint64(rng.IntN(3)) {
			bits.SetBitAt(b, true)
		}

		committeeBits := bitfield.NewBitvector64()
		committeeBits.SetBitAt(i*2, true)
		committeeBits.SetBitAt(i*2+1, true)
		attestations = append(attestations, &electra.Attestation{
			AggregationBits: bits,
			Data: &phase0.AttestationData{
				Slot:            phase0.Slot(slot - 1),
				Index:           0,
				BeaconBlockRoot: c.slotRoot(slot - 1),
				Source:          &phase0.Checkpoint{Epoch: phase0.Epoch(epoch - 1), Root: c.epochBoundaryRoot(epoch - 1)},
				Target:          &phase0.Checkpoint{Epoch: phase0.Epoch(epoch), Root: c.epochBoundaryRoot(epoch)},
			},
			Signature:     sig(slot + i),
			CommitteeBits: committeeBits,
		})
	}

	txs := make([]bellatrix.Transaction, transactionsPerBlock)
	for i := range txs {
		tx := make([]byte, 100+rng.IntN(400))
		fill(tx)
		tx[0] = 0x02
		txs[i] = tx
	}

	withdrawals := make([]*capella.Withdrawal, 16)
	for i := range withdrawals {
		var addr bellatrix.ExecutionAddress
		fill(addr[:])
		withdrawals[i] = &capella.Withdrawal{
			Index:          capella.WithdrawalIndex(slot*16 + uint64(i)),
			ValidatorIndex: phase0.ValidatorIndex(rng.Uint64N(c.validators)),
			Address:        addr,
			Amount:         phase0.Gwei(rng.Uint64N(100_000_000)),
		}
	}

	commitments := make([]deneb.KZGCommitment, blobsPerBlock)
	for i := range commitments {
		fill(commitments[i][:])
	}

	var feeRecipient bellatrix.ExecutionAddress
	fill(feeRecipient[:])

	var logsBloom [256]byte
	fill(logsBloom[:])

	var prevRandao, graffiti [32]byte
	fill(prevRandao[:])
	copy(graffiti[:], "xatu bench mock")

	syncBits := bitfield.NewBitvector512()
	for i := uint64(0); i < syncCommitteeSize; i++ {
		syncBits.SetBitAt(i, rng.IntN(10) > 0)
	}

	var stateRoot, receiptsRoot, ethStateRoot phase0.Root
	fill(stateRoot[:])
	fill(receiptsRoot[:])
	fill(ethStateRoot[:])

	gasUsed := 21_000_000 + rng.Uint64N(20_000_000)
	baseFee := uint256.NewInt(1_000_000_000 + rng.Uint64N(5_000_000_000))

	randaoReveal := sig(slot * 7)
	if randao != nil {
		randaoReveal = *randao
	}

	eth1Data := &phase0.ETH1Data{
		DepositRoot:  hashRoot(3, epoch),
		DepositCount: 2_000_000,
		BlockHash:    blockHash(epoch),
	}
	syncAggregate := &altair.SyncAggregate{
		SyncCommitteeBits:      syncBits,
		SyncCommitteeSignature: sig(slot * 11),
	}
	proposer := phase0.ValidatorIndex(c.proposer(slot))
	parentRoot := c.slotRoot(slot - 1)
	signature := sig(slot * 13)

	proposerSlashings := []*phase0.ProposerSlashing{}
	phase0Slashings := []*phase0.AttesterSlashing{}
	deposits := []*phase0.Deposit{}
	exits := []*phase0.SignedVoluntaryExit{}
	blsChanges := []*capella.SignedBLSToExecutionChange{}

	if c.fork != "electra" && c.fork != "fulu" {
		header := func(i uint64) *phase0.SignedBeaconBlockHeader {
			return &phase0.SignedBeaconBlockHeader{
				Message: &phase0.BeaconBlockHeader{
					Slot:          phase0.Slot(slot - 2),
					ProposerIndex: proposer,
					ParentRoot:    hashRoot(23, slot, i),
					StateRoot:     hashRoot(24, slot, i),
					BodyRoot:      hashRoot(25, slot, i),
				},
				Signature: sig(slot + 500 + i),
			}
		}
		proposerSlashings = []*phase0.ProposerSlashing{{SignedHeader1: header(1), SignedHeader2: header(2)}}

		indexed := func(i uint64) *phase0.IndexedAttestation {
			return &phase0.IndexedAttestation{
				AttestingIndices: []uint64{i, i + 7, i + 11},
				Data:             attestations[i%attestationsPerBlock].Data,
				Signature:        sig(slot + 100 + i),
			}
		}
		phase0Slashings = []*phase0.AttesterSlashing{{Attestation1: indexed(1), Attestation2: indexed(2)}}

		proof := make([][]byte, 33)
		for i := range proof {
			r := hashRoot(22, slot, uint64(i))
			proof[i] = r[:]
		}

		credentials := hashRoot(26, slot)
		deposits = []*phase0.Deposit{{
			Proof: proof,
			Data: &phase0.DepositData{
				PublicKey:             pubkeyBytes(slot),
				WithdrawalCredentials: credentials[:],
				Amount:                32_000_000_000,
				Signature:             sig(slot + 200),
			},
		}}
		exits = []*phase0.SignedVoluntaryExit{{
			Message:   &phase0.VoluntaryExit{Epoch: phase0.Epoch(epoch - 1), ValidatorIndex: phase0.ValidatorIndex(slot % c.validators)},
			Signature: sig(slot + 300),
		}}
		blsChanges = []*capella.SignedBLSToExecutionChange{{
			Message: &capella.BLSToExecutionChange{
				ValidatorIndex:     phase0.ValidatorIndex((slot + 1) % c.validators),
				FromBLSPubkey:      pubkeyBytes(slot + 1),
				ToExecutionAddress: feeRecipient,
			},
			Signature: sig(slot + 400),
		}}
	}

	phase0Atts := make([]*phase0.Attestation, len(attestations))
	for i, a := range attestations {
		bits := bitfield.NewBitlist(c.committeeSize)
		for b := uint64(i % 3); b < c.committeeSize; b += 1 + uint64(i%4) {
			bits.SetBitAt(b, true)
		}

		phase0Atts[i] = &phase0.Attestation{AggregationBits: bits, Data: a.Data, Signature: a.Signature}
	}

	var baseFeeLE [32]byte
	baseFeeBE := baseFee.Bytes32()
	for i := range baseFeeBE {
		baseFeeLE[i] = baseFeeBE[31-i]
	}

	denebPayload := &deneb.ExecutionPayload{
		ParentHash:    phase0.Hash32(hashRoot(5, slot-1)),
		FeeRecipient:  feeRecipient,
		StateRoot:     ethStateRoot,
		ReceiptsRoot:  receiptsRoot,
		LogsBloom:     logsBloom,
		PrevRandao:    prevRandao,
		BlockNumber:   slot - 11_000_000,
		GasLimit:      45_000_000,
		GasUsed:       gasUsed,
		Timestamp:     uint64(c.slotStart(slot).Unix()),
		ExtraData:     []byte("bench"),
		BaseFeePerGas: baseFee,
		BlockHash:     phase0.Hash32(hashRoot(5, slot)),
		Transactions:  txs,
		Withdrawals:   withdrawals,
		BlobGasUsed:   blobsPerBlock * 131072,
		ExcessBlobGas: 0,
	}
	bellatrixPayload := &bellatrix.ExecutionPayload{
		ParentHash:      denebPayload.ParentHash,
		FeeRecipient:    feeRecipient,
		StateRoot:       ethStateRoot,
		ReceiptsRoot:    receiptsRoot,
		LogsBloom:       logsBloom,
		PrevRandao:      prevRandao,
		BlockNumber:     denebPayload.BlockNumber,
		GasLimit:        denebPayload.GasLimit,
		GasUsed:         gasUsed,
		Timestamp:       denebPayload.Timestamp,
		ExtraData:       denebPayload.ExtraData,
		BaseFeePerGasLE: baseFeeLE,
		BlockHash:       denebPayload.BlockHash,
		Transactions:    txs,
	}
	capellaPayload := &capella.ExecutionPayload{
		ParentHash:      denebPayload.ParentHash,
		FeeRecipient:    feeRecipient,
		StateRoot:       ethStateRoot,
		ReceiptsRoot:    receiptsRoot,
		LogsBloom:       logsBloom,
		PrevRandao:      prevRandao,
		BlockNumber:     denebPayload.BlockNumber,
		GasLimit:        denebPayload.GasLimit,
		GasUsed:         gasUsed,
		Timestamp:       denebPayload.Timestamp,
		ExtraData:       denebPayload.ExtraData,
		BaseFeePerGasLE: baseFeeLE,
		BlockHash:       denebPayload.BlockHash,
		Transactions:    txs,
		Withdrawals:     withdrawals,
	}

	finish := func(signed, message any, root phase0.Root) builtBlock {
		data, err := json.Marshal(signed)
		if err != nil {
			log.Fatalf("block json: %v", err)
		}

		return builtBlock{
			root:    root,
			body:    fmt.Appendf(nil, `{"version":"%s","execution_optimistic":false,"finalized":false,"data":%s}`, c.fork, data),
			message: message,
		}
	}

	switch c.fork {
	case "phase0":
		m := &phase0.BeaconBlock{Slot: phase0.Slot(slot), ProposerIndex: proposer, ParentRoot: parentRoot, StateRoot: stateRoot, Body: &phase0.BeaconBlockBody{
			RANDAOReveal: randaoReveal, ETH1Data: eth1Data, Graffiti: graffiti, ProposerSlashings: proposerSlashings,
			AttesterSlashings: phase0Slashings, Attestations: phase0Atts, Deposits: deposits, VoluntaryExits: exits,
		}}

		return finish(&phase0.SignedBeaconBlock{Message: m, Signature: signature}, m, hashTreeRoot(m))
	case "altair":
		m := &altair.BeaconBlock{Slot: phase0.Slot(slot), ProposerIndex: proposer, ParentRoot: parentRoot, StateRoot: stateRoot, Body: &altair.BeaconBlockBody{
			RANDAOReveal: randaoReveal, ETH1Data: eth1Data, Graffiti: graffiti, ProposerSlashings: proposerSlashings,
			AttesterSlashings: phase0Slashings, Attestations: phase0Atts, Deposits: deposits, VoluntaryExits: exits,
			SyncAggregate: syncAggregate,
		}}

		return finish(&altair.SignedBeaconBlock{Message: m, Signature: signature}, m, hashTreeRoot(m))
	case "bellatrix":
		m := &bellatrix.BeaconBlock{Slot: phase0.Slot(slot), ProposerIndex: proposer, ParentRoot: parentRoot, StateRoot: stateRoot, Body: &bellatrix.BeaconBlockBody{
			RANDAOReveal: randaoReveal, ETH1Data: eth1Data, Graffiti: graffiti, ProposerSlashings: proposerSlashings,
			AttesterSlashings: phase0Slashings, Attestations: phase0Atts, Deposits: deposits, VoluntaryExits: exits,
			SyncAggregate: syncAggregate, ExecutionPayload: bellatrixPayload,
		}}

		return finish(&bellatrix.SignedBeaconBlock{Message: m, Signature: signature}, m, hashTreeRoot(m))
	case "capella":
		m := &capella.BeaconBlock{Slot: phase0.Slot(slot), ProposerIndex: proposer, ParentRoot: parentRoot, StateRoot: stateRoot, Body: &capella.BeaconBlockBody{
			RANDAOReveal: randaoReveal, ETH1Data: eth1Data, Graffiti: graffiti, ProposerSlashings: proposerSlashings,
			AttesterSlashings: phase0Slashings, Attestations: phase0Atts, Deposits: deposits, VoluntaryExits: exits,
			SyncAggregate: syncAggregate, ExecutionPayload: capellaPayload, BLSToExecutionChanges: blsChanges,
		}}

		return finish(&capella.SignedBeaconBlock{Message: m, Signature: signature}, m, hashTreeRoot(m))
	case "deneb":
		m := &deneb.BeaconBlock{Slot: phase0.Slot(slot), ProposerIndex: proposer, ParentRoot: parentRoot, StateRoot: stateRoot, Body: &deneb.BeaconBlockBody{
			RANDAOReveal: randaoReveal, ETH1Data: eth1Data, Graffiti: graffiti, ProposerSlashings: proposerSlashings,
			AttesterSlashings: phase0Slashings, Attestations: phase0Atts, Deposits: deposits, VoluntaryExits: exits,
			SyncAggregate: syncAggregate, ExecutionPayload: denebPayload, BLSToExecutionChanges: blsChanges,
			BlobKZGCommitments: commitments,
		}}

		return finish(&deneb.SignedBeaconBlock{Message: m, Signature: signature}, m, hashTreeRoot(m))
	case "gloas":
		return c.buildGloasBlock(slot, rng, gloasParts{
			randao: randaoReveal, eth1Data: eth1Data, graffiti: graffiti, proposer: proposer, parentRoot: parentRoot,
			stateRoot: stateRoot, signature: signature, syncAggregate: syncAggregate, attestations: attestations,
			proposerSlashings: proposerSlashings, phase0Slashings: phase0Slashings, deposits: deposits, exits: exits,
			blsChanges: blsChanges, payload: denebPayload, commitments: commitments, sig: sig, finish: finish,
		})
	}

	m := &electra.BeaconBlock{
		Slot:          phase0.Slot(slot),
		ProposerIndex: proposer,
		ParentRoot:    parentRoot,
		StateRoot:     stateRoot,
		Body: &electra.BeaconBlockBody{
			RANDAOReveal:          randaoReveal,
			ETH1Data:              eth1Data,
			Graffiti:              graffiti,
			ProposerSlashings:     proposerSlashings,
			AttesterSlashings:     []*electra.AttesterSlashing{},
			Attestations:          attestations,
			Deposits:              deposits,
			VoluntaryExits:        exits,
			SyncAggregate:         syncAggregate,
			ExecutionPayload:      denebPayload,
			BLSToExecutionChanges: blsChanges,
			BlobKZGCommitments:    commitments,
			ExecutionRequests: &electra.ExecutionRequests{
				Deposits:       []*electra.DepositRequest{},
				Withdrawals:    []*electra.WithdrawalRequest{},
				Consolidations: []*electra.ConsolidationRequest{},
			},
		},
	}

	return finish(&electra.SignedBeaconBlock{Message: m, Signature: signature}, m, hashTreeRoot(m))
}

type gloasParts struct {
	randao            phase0.BLSSignature
	eth1Data          *phase0.ETH1Data
	graffiti          [32]byte
	proposer          phase0.ValidatorIndex
	parentRoot        phase0.Root
	stateRoot         phase0.Root
	signature         phase0.BLSSignature
	syncAggregate     *altair.SyncAggregate
	attestations      []*electra.Attestation
	proposerSlashings []*phase0.ProposerSlashing
	phase0Slashings   []*phase0.AttesterSlashing
	deposits          []*phase0.Deposit
	exits             []*phase0.SignedVoluntaryExit
	blsChanges        []*capella.SignedBLSToExecutionChange
	payload           *deneb.ExecutionPayload
	commitments       []deneb.KZGCommitment
	sig               func(uint64) phase0.BLSSignature
	finish            func(signed, message any, root phase0.Root) builtBlock
}

func (c *chain) gloasRequests(slot uint64, sig func(uint64) phase0.BLSSignature) *gloas.ExecutionRequests {
	credentials := hashRoot(27, slot)

	return &gloas.ExecutionRequests{
		Deposits: []*electra.DepositRequest{{
			Pubkey: pubkeyBytes(slot + 2), WithdrawalCredentials: credentials[:], Amount: 32_000_000_000,
			Signature: sig(slot + 600), Index: slot,
		}},
		Withdrawals: []*electra.WithdrawalRequest{{
			SourceAddress: address(28, slot), ValidatorPubkey: pubkeyBytes(slot + 3), Amount: 1_000_000_000,
		}},
		Consolidations: []*electra.ConsolidationRequest{{
			SourceAddress: address(29, slot), SourcePubkey: pubkeyBytes(slot + 4), TargetPubkey: pubkeyBytes(slot + 5),
		}},
		BuilderDeposits: []*gloas.BuilderDepositRequest{{
			Pubkey: pubkeyBytes(slot + 6), WithdrawalCredentials: credentials[:], Amount: 64_000_000_000, Signature: sig(slot + 700),
		}},
		BuilderExits: []*gloas.BuilderExitRequest{{
			SourceAddress: address(30, slot), Pubkey: pubkeyBytes(slot + 7),
		}},
	}
}

func (c *chain) executionPayloadBid(slot, n uint64, commitments []deneb.KZGCommitment, feeRecipient bellatrix.ExecutionAddress) *gloas.SignedExecutionPayloadBid {
	var prevRandao phase0.Root
	copy(prevRandao[:], blockHash(slot/slotsPerEpoch))

	return &gloas.SignedExecutionPayloadBid{
		Message: &gloas.ExecutionPayloadBid{
			ParentBlockHash:       phase0.Hash32(hashRoot(5, slot-1)),
			ParentBlockRoot:       c.slotRoot(slot - 1),
			BlockHash:             phase0.Hash32(hashRoot(31, slot, n)),
			PrevRandao:            prevRandao,
			FeeRecipient:          feeRecipient,
			GasLimit:              60_000_000,
			BuilderIndex:          gloas.BuilderIndex(n % 64),
			Slot:                  phase0.Slot(slot),
			Value:                 phase0.Gwei(10_000_000 + n*1000),
			ExecutionPayment:      phase0.Gwei(n % 3 * 1_000_000),
			BlobKZGCommitments:    commitments,
			ExecutionRequestsRoot: hashRoot(32, slot, n),
		},
		Signature: c.sigBytes[n%uint64(len(c.sigBytes))],
	}
}

func (c *chain) buildGloasBlock(slot uint64, rng *rand.Rand, p gloasParts) builtBlock {
	attestations := make([]*gloas.Attestation, len(p.attestations))
	for i, a := range p.attestations {
		attestations[i] = &gloas.Attestation{AggregationBits: a.AggregationBits, Data: a.Data, Signature: a.Signature, CommitteeBits: a.CommitteeBits}
	}

	slashings := make([]*gloas.AttesterSlashing, len(p.phase0Slashings))
	for i, s := range p.phase0Slashings {
		indexed := func(a *phase0.IndexedAttestation) *gloas.IndexedAttestation {
			return &gloas.IndexedAttestation{AttestingIndices: a.AttestingIndices, Data: a.Data, Signature: a.Signature}
		}
		slashings[i] = &gloas.AttesterSlashing{Attestation1: indexed(s.Attestation1), Attestation2: indexed(s.Attestation2)}
	}

	payloadAttestations := make([]*gloas.PayloadAttestation, 2)
	for i := range payloadAttestations {
		bits := bitfield.NewBitvector512()
		for b := uint64(0); b < 512; b++ {
			bits.SetBitAt(b, rng.IntN(4) > 0)
		}

		payloadAttestations[i] = &gloas.PayloadAttestation{
			AggregationBits: bits,
			Data: &gloas.PayloadAttestationData{
				BeaconBlockRoot:   c.slotRoot(slot - 1),
				Slot:              phase0.Slot(slot - 1),
				PayloadPresent:    i == 0,
				BlobDataAvailable: slot%2 == 0,
			},
			Signature: p.sig(slot + 800 + uint64(i)),
		}
	}

	bid := c.executionPayloadBid(slot, slot, p.commitments, p.payload.FeeRecipient)
	bid.Message.BlockHash = p.payload.BlockHash
	bid.Message.BuilderIndex = gloas.BuilderIndex(1<<64 - 1)
	bid.Message.Value = 0
	bid.Message.ExecutionPayment = 0

	m := &gloas.BeaconBlock{
		Slot:          phase0.Slot(slot),
		ProposerIndex: p.proposer,
		ParentRoot:    p.parentRoot,
		StateRoot:     p.stateRoot,
		Body: &gloas.BeaconBlockBody{
			RANDAOReveal:              p.randao,
			ETH1Data:                  p.eth1Data,
			Graffiti:                  p.graffiti,
			ProposerSlashings:         p.proposerSlashings,
			AttesterSlashings:         slashings,
			Attestations:              attestations,
			Deposits:                  p.deposits,
			VoluntaryExits:            p.exits,
			SyncAggregate:             p.syncAggregate,
			BLSToExecutionChanges:     p.blsChanges,
			SignedExecutionPayloadBid: bid,
			PayloadAttestations:       payloadAttestations,
			ParentExecutionRequests:   c.gloasRequests(slot-1, p.sig),
		},
	}

	root := hashTreeRoot(m)
	b := p.finish(&gloas.SignedBeaconBlock{Message: m, Signature: p.signature}, m, root)
	pl := p.payload
	b.envelope = &gloas.ExecutionPayloadEnvelope{
		Payload: &gloas.ExecutionPayload{
			ParentHash: pl.ParentHash, FeeRecipient: pl.FeeRecipient, StateRoot: pl.StateRoot, ReceiptsRoot: pl.ReceiptsRoot,
			LogsBloom: pl.LogsBloom, PrevRandao: pl.PrevRandao, BlockNumber: pl.BlockNumber, GasLimit: pl.GasLimit,
			GasUsed: pl.GasUsed, Timestamp: pl.Timestamp, ExtraData: pl.ExtraData, BaseFeePerGas: pl.BaseFeePerGas,
			BlockHash: pl.BlockHash, Transactions: pl.Transactions, Withdrawals: pl.Withdrawals, BlobGasUsed: pl.BlobGasUsed,
			ExcessBlobGas: pl.ExcessBlobGas, BlockAccessList: gloas.BlockAccessList{0xc0}, SlotNumber: slot,
		},
		ExecutionRequests:     c.gloasRequests(slot, p.sig),
		BuilderIndex:          bid.Message.BuilderIndex,
		BeaconBlockRoot:       root,
		ParentBeaconBlockRoot: p.parentRoot,
	}

	return b
}

func proposalJSON(fork string, b builtBlock) []byte {
	message, err := json.Marshal(b.message)
	if err != nil {
		log.Fatalf("proposal json: %v", err)
	}

	data := message
	if forkIndex(fork) >= forkIndex("deneb") {
		data = fmt.Appendf(nil, `{"block":%s,"kzg_proofs":[],"blobs":[]}`, message)
	}

	return fmt.Appendf(nil, `{"version":"%s","execution_payload_blinded":false,"execution_payload_value":"12345678901234567","consensus_block_value":"23456789012345678","data":%s}`, fork, data)
}

func proposalV4JSON(slot uint64, b builtBlock) ([]byte, bool) {
	message, err := json.Marshal(b.message)
	if err != nil {
		log.Fatalf("proposal json: %v", err)
	}

	if slot%2 == 1 {
		return fmt.Appendf(nil, `{"version":"gloas","consensus_block_value":"23456789012345678","execution_payload_value":"0","execution_payload_included":false,"data":%s}`, message), false
	}

	envelope, err := json.Marshal(b.envelope)
	if err != nil {
		log.Fatalf("envelope json: %v", err)
	}

	return fmt.Appendf(nil, `{"version":"gloas","consensus_block_value":"23456789012345678","execution_payload_value":"45123456789012345678","execution_payload_included":true,"data":{"block":%s,"execution_payload_envelope":%s,"kzg_proofs":[],"blobs":[]}}`, message, envelope), true
}

func (c *chain) addBlock(slot uint64, root phase0.Root, body []byte, canonical bool) {
	c.mu.Lock()
	defer c.mu.Unlock()

	c.blocks[root] = body
	c.blockOrder = append(c.blockOrder, root)

	if canonical {
		c.slotRoots[slot] = root
	}

	for len(c.blockOrder) > maxCachedBlocks {
		delete(c.blocks, c.blockOrder[0])
		c.blockOrder = c.blockOrder[1:]
	}

	for s := range c.slotRoots {
		if s+4*slotsPerEpoch < slot {
			delete(c.slotRoots, s)
		}
	}
}

type subscriber struct {
	ch chan []byte

	disconnectAt atomic.Int64
	stopped      atomic.Bool
	slow         chan struct{}
}

func newSubscriber() *subscriber {
	s := &subscriber{ch: make(chan []byte, subscriberChannelDepth), slow: make(chan struct{})}
	s.disconnectAt.Store(math.MaxInt64)

	return s
}

// overLimit applies Teku's EventSubscriber rule: an event that finds maxPending events still waiting
// to be written starts a one second tolerance, and the first event after it ends closes the stream.
// An event that finds fewer waiting resets the tolerance.
func (s *subscriber) overLimit(maxPending int, now time.Time) (closeNow, drop bool) {
	if maxPending <= 0 {
		return false, false
	}

	if len(s.ch) < maxPending {
		s.disconnectAt.Store(math.MaxInt64)

		return false, false
	}

	ms := now.UnixMilli()
	if at := s.disconnectAt.Load(); at <= ms {
		return s.stopped.CompareAndSwap(false, true), true
	} else if ms+excessiveQueuingToleranceMs < at {
		s.disconnectAt.Store(ms + excessiveQueuingToleranceMs)
	}

	return false, false
}

type broker struct {
	maxPending int
	slowCloses map[string]*atomic.Uint64

	mu      sync.RWMutex
	subs    map[string]map[*subscriber]struct{}
	sent    map[string]*atomic.Uint64
	dropped map[string]*atomic.Uint64
	rates   map[string]*atomic.Uint64
	open    atomic.Bool

	written    map[string]*atomic.Uint64
	missed     map[string]*atomic.Uint64
	discarded  map[string]*atomic.Uint64
	subscribes map[string]*atomic.Uint64
	replayed   map[string]*atomic.Uint64
	subscribed map[string]*atomic.Bool
	kick       chan struct{}
	replay     atomic.Int64
	recent     map[string][][]byte
}

const (
	maxReplay                   = 4096
	maxFlushBatch               = 1024
	excessiveQueuingToleranceMs = 1000
)

func topicOf(msg []byte) string {
	rest := strings.TrimPrefix(string(msg[:min(len(msg), 64)]), "event: ")
	if i := strings.IndexByte(rest, '\n'); i >= 0 {
		return rest[:i]
	}

	return rest
}

func (b *broker) add(m map[string]*atomic.Uint64, topic string, n uint64) {
	if c, ok := m[topic]; ok {
		c.Add(n)
	}
}

func newBroker() *broker {
	b := &broker{
		subs:    map[string]map[*subscriber]struct{}{},
		sent:    map[string]*atomic.Uint64{},
		dropped: map[string]*atomic.Uint64{},
		rates:   map[string]*atomic.Uint64{},

		written:    map[string]*atomic.Uint64{},
		missed:     map[string]*atomic.Uint64{},
		discarded:  map[string]*atomic.Uint64{},
		subscribes: map[string]*atomic.Uint64{},
		replayed:   map[string]*atomic.Uint64{},
		subscribed: map[string]*atomic.Bool{},
		kick:       make(chan struct{}),
		recent:     map[string][][]byte{},
		slowCloses: map[string]*atomic.Uint64{},
	}
	for _, t := range rateTopics {
		b.slowCloses[t] = &atomic.Uint64{}
		b.subs[t] = map[*subscriber]struct{}{}
		b.sent[t] = &atomic.Uint64{}
		b.dropped[t] = &atomic.Uint64{}
		b.rates[t] = &atomic.Uint64{}
		b.written[t] = &atomic.Uint64{}
		b.missed[t] = &atomic.Uint64{}
		b.discarded[t] = &atomic.Uint64{}
		b.subscribes[t] = &atomic.Uint64{}
		b.replayed[t] = &atomic.Uint64{}
		b.subscribed[t] = &atomic.Bool{}
	}

	return b
}

func (b *broker) hasSubscribers(topic string) bool {
	b.mu.RLock()
	defer b.mu.RUnlock()

	return len(b.subs[topic]) > 0
}

func (b *broker) publish(topic string, data []byte) {
	msg := make([]byte, 0, len(data)+len(topic)+16)
	msg = append(msg, "event: "...)
	msg = append(msg, topic...)
	msg = append(msg, "\ndata: "...)
	msg = append(msg, data...)
	msg = append(msg, "\n\n"...)

	if b.replay.Load() > 0 {
		b.mu.Lock()
		r := append(b.recent[topic], msg)
		if len(r) > maxReplay {
			r = r[len(r)-maxReplay:]
		}
		b.recent[topic] = r
		b.mu.Unlock()
	}

	b.mu.RLock()
	subs := make([]*subscriber, 0, len(b.subs[topic]))
	for s := range b.subs[topic] {
		subs = append(subs, s)
	}
	b.mu.RUnlock()

	delivered := len(subs) > 0
	now := time.Now()
	for _, s := range subs {
		if closeNow, drop := s.overLimit(b.maxPending, now); drop {
			if closeNow {
				close(s.slow)
				b.add(b.slowCloses, topic, 1)
			}

			delivered = false

			continue
		}

		if !b.open.Load() {
			s.ch <- msg

			continue
		}

		select {
		case s.ch <- msg:
		default:
			delivered = false

			if c, ok := b.dropped[topic]; ok {
				c.Add(1)
			}
		}
	}

	if delivered {
		if c, ok := b.sent[topic]; ok {
			c.Add(1)
		}
	}
}

type generator struct {
	c   *chain
	b   *broker
	seq atomic.Uint64
}

func (c *chain) unique(n uint64) (slot, committee, pos, sig uint64) {
	pos = n % c.committeeSize
	n /= c.committeeSize
	committee = n % committeesPerSlot
	n /= committeesPerSlot
	sig = n % uint64(len(c.signatures))
	n /= uint64(len(c.signatures))
	slot = c.currentSlot() - n%slotsPerEpoch

	return slot, committee, pos, sig
}

func (g *generator) attestation(n uint64) []byte {
	c := g.c
	slot, committee, pos, sig := c.unique(n)
	bits := bitfield.NewBitlist(c.committeeSize)
	bits.SetBitAt(pos, true)

	if n%4 != 0 {
		for b := n % 3; b < c.committeeSize; b += 1 + (n+b)%4 {
			bits.SetBitAt(b, true)
		}
	}

	committeeBits := make([]byte, 8)
	committeeBits[committee/8] |= 1 << (committee % 8)

	buf := make([]byte, 0, 640)
	buf = append(buf, `{"aggregation_bits":"0x`...)
	buf = hex.AppendEncode(buf, bits.Bytes())
	buf = append(buf, `","data":`...)
	buf = c.eventAttestationData(buf, slot, n)
	buf = append(buf, `,"signature":"`...)
	buf = append(buf, c.signatures[sig]...)
	buf = append(buf, `","committee_bits":"0x`...)
	buf = hex.AppendEncode(buf, committeeBits)

	return append(buf, `"}`...)
}

func (g *generator) singleAttestation(n uint64) []byte {
	c := g.c
	slot, committee, pos, sig := c.unique(n)
	buf := make([]byte, 0, 512)
	buf = fmt.Appendf(buf, `{"committee_index":"%d","attester_index":"%d","data":`, committee, c.member(slot/slotsPerEpoch, slot, committee, pos))
	buf = c.eventAttestationData(buf, slot, n)
	buf = append(buf, `,"signature":"`...)
	buf = append(buf, c.signatures[sig]...)

	return append(buf, `"}`...)
}

func (g *generator) event(topic string, n uint64) []byte {
	c := g.c
	slot := c.currentSlot()
	epoch := slot / slotsPerEpoch

	switch topic {
	case "attestation":
		return g.attestation(n)
	case "single_attestation":
		return g.singleAttestation(n)
	case "head":
		r := hashRoot(6, n)

		return fmt.Appendf(nil, `{"slot":"%d","block":"%s","state":"%s","epoch_transition":false,"previous_duty_dependent_root":"%s","current_duty_dependent_root":"%s","execution_optimistic":false}`,
			slot, rootHex(r), rootHex(hashRoot(7, n)), rootHex(c.epochBoundaryRoot(epoch-1)), rootHex(c.epochBoundaryRoot(epoch)))
	case "block", "block_gossip":
		r := hashRoot(8, n)
		canonical := c.slotRoot(slot)
		c.mu.RLock()
		body := c.blocks[canonical]
		c.mu.RUnlock()

		if body != nil {
			c.addBlock(slot, r, body, false)
		}

		if topic == "block_gossip" {
			return fmt.Appendf(nil, `{"slot":"%d","block":"%s"}`, slot, rootHex(r))
		}

		return fmt.Appendf(nil, `{"slot":"%d","block":"%s","execution_optimistic":false}`, slot, rootHex(r))
	case "blob_sidecar":
		var commitment [48]byte
		h := hashRoot(9, n)
		copy(commitment[:], h[:])
		copy(commitment[32:], h[:16])
		vh := sha256.Sum256(commitment[:])
		vh[0] = 0x01

		return fmt.Appendf(nil, `{"block_root":"%s","index":"%d","slot":"%d","kzg_commitment":"0x%x","versioned_hash":"0x%x"}`,
			rootHex(c.slotRoot(slot)), n%blobsPerBlock, slot, commitment, vh)
	case "data_column_sidecar":
		h := hashRoot(11, n)

		return fmt.Appendf(nil, `{"block_root":"%s","index":"%d","slot":"%d","kzg_commitments":["0x%x%x"]}`,
			rootHex(hashRoot(10, n)), n%128, slot, h, h[:16])
	case "voluntary_exit":
		return fmt.Appendf(nil, `{"message":{"epoch":"%d","validator_index":"%d"},"signature":"%s"}`,
			epoch, n%c.validators, c.signatures[n%uint64(len(c.signatures))])
	case "contribution_and_proof":
		bits := make([]byte, 16)
		binary.LittleEndian.PutUint64(bits, n*0x9e3779b97f4a7c15)

		return fmt.Appendf(nil, `{"message":{"aggregator_index":"%d","contribution":{"slot":"%d","beacon_block_root":"%s","subcommittee_index":"%d","aggregation_bits":"0x%x","signature":"%s"},"selection_proof":"%s"},"signature":"%s"}`,
			n%c.validators, slot, rootHex(c.slotRoot(slot)), n%4, bits,
			c.signatures[n%uint64(len(c.signatures))], c.signatures[(n+1)%uint64(len(c.signatures))], c.signatures[(n+2)%uint64(len(c.signatures))])
	case "chain_reorg":
		return fmt.Appendf(nil, `{"slot":"%d","depth":"1","old_head_block":"%s","new_head_block":"%s","old_head_state":"%s","new_head_state":"%s","epoch":"%d","execution_optimistic":false}`,
			slot, rootHex(hashRoot(12, n)), rootHex(c.slotRoot(slot)), rootHex(hashRoot(13, n)), rootHex(hashRoot(14, n)), epoch)
	case "finalized_checkpoint":
		return fmt.Appendf(nil, `{"block":"%s","state":"%s","epoch":"%d","execution_optimistic":false}`,
			rootHex(hashRoot(15, n)), rootHex(hashRoot(16, n)), epoch-2+n)
	case "fast_confirmation":
		return fmt.Appendf(nil, `{"block":"%s","slot":"%d","current_slot":"%d"}`, rootHex(hashRoot(17, n)), slot, slot)
	case "execution_payload_bid":
		commitments := make([]deneb.KZGCommitment, n%4)
		for i := range commitments {
			h := hashRoot(33, n, uint64(i))
			copy(commitments[i][:], h[:])
			copy(commitments[i][32:], h[:16])
		}

		return versionedEvent(n, c.executionPayloadBid(slot, n, commitments, address(34, n%16)))
	case "proposer_preferences":
		proposal := slot + 1 + n%slotsPerEpoch

		return versionedEvent(n, &gloas.SignedProposerPreferences{
			Message: &gloas.ProposerPreferences{
				DependentRoot:  c.epochBoundaryRoot(proposal/slotsPerEpoch - 1),
				ProposalSlot:   phase0.Slot(proposal),
				ValidatorIndex: phase0.ValidatorIndex(c.proposer(proposal)),
				FeeRecipient:   address(35, c.proposer(proposal)),
				TargetGasLimit: 60_000_000,
			},
			Signature: c.sigBytes[n%uint64(len(c.sigBytes))],
		})
	case "payload_attestation_message":
		return versionedEvent(n, &gloas.PayloadAttestationMessage{
			ValidatorIndex: phase0.ValidatorIndex(c.member(epoch, slot, n%committeesPerSlot, n%c.committeeSize)),
			Data: &gloas.PayloadAttestationData{
				BeaconBlockRoot:   c.slotRoot(slot),
				Slot:              phase0.Slot(slot),
				PayloadPresent:    n%5 != 0,
				BlobDataAvailable: n%3 != 0,
			},
			Signature: c.sigBytes[n%uint64(len(c.sigBytes))],
		})
	case "execution_payload", "execution_payload_gossip":
		optimistic := ""
		if topic == "execution_payload" {
			optimistic = `,"execution_optimistic":false`
		}

		return fmt.Appendf(nil, `{"slot":"%d","builder_index":"%d","block_hash":"%s","block_root":"%s"%s}`,
			slot, n%64, rootHex(hashRoot(31, slot, n)), rootHex(hashRoot(36, n)), optimistic)
	case "execution_payload_available":
		return fmt.Appendf(nil, `{"slot":"%d","block_root":"%s"}`, slot, rootHex(hashRoot(36, n)))
	}

	return nil
}

// Lighthouse wraps ePBS events with their fork version and Prysm sends them bare;
// even n does the former, odd n the latter.
func versionedEvent(n uint64, v any) []byte {
	data, err := json.Marshal(v)
	if err != nil {
		log.Fatalf("event json: %v", err)
	}

	if n%2 == 1 {
		return data
	}

	return fmt.Appendf(nil, `{"version":"gloas","data":%s}`, data)
}

func (g *generator) runTopic(topic string) {
	const tick = 5 * time.Millisecond

	last := time.Now()
	credit := 0.0
	missed := 0.0

	for {
		time.Sleep(tick)

		now := time.Now()
		rate := float64(g.b.rates[topic].Load())
		credit += rate * now.Sub(last).Seconds()
		last = now

		if rate == 0 || !g.b.hasSubscribers(topic) {
			if rate > 0 && g.b.subscribed[topic].Load() {
				missed += credit
				if whole := uint64(missed); whole > 0 {
					missed -= float64(whole)
					g.b.missed[topic].Add(whole)
				}
			}

			credit = 0

			continue
		}

		if limit := max(rate*0.02, 1); credit > limit {
			credit = limit
		}

		for credit >= 1 {
			credit--
			g.b.publish(topic, g.event(topic, g.seq.Add(1)))
		}
	}
}

func (g *generator) runChain() {
	c := g.c
	for {
		slot := c.currentSlot() + 1
		time.Sleep(time.Until(c.slotStart(slot)))

		b := c.buildBlock(slot, nil)
		root := b.root
		c.addBlock(slot, root, b.body, true)

		epoch := slot / slotsPerEpoch
		g.b.publish("block_gossip", fmt.Appendf(nil, `{"slot":"%d","block":"%s"}`, slot, rootHex(root)))
		g.b.publish("block", fmt.Appendf(nil, `{"slot":"%d","block":"%s","execution_optimistic":false}`, slot, rootHex(root)))
		g.b.publish("head", fmt.Appendf(nil, `{"slot":"%d","block":"%s","state":"%s","epoch_transition":%t,"previous_duty_dependent_root":"%s","current_duty_dependent_root":"%s","execution_optimistic":false}`,
			slot, rootHex(root), rootHex(hashRoot(18, slot)), slot%slotsPerEpoch == 0, rootHex(c.epochBoundaryRoot(epoch-1)), rootHex(c.epochBoundaryRoot(epoch))))

		for i := uint64(0); i < blobsPerBlock; i++ {
			var commitment [48]byte
			h := hashRoot(19, slot*blobsPerBlock+i)
			copy(commitment[:], h[:])
			vh := sha256.Sum256(commitment[:])
			vh[0] = 0x01
			g.b.publish("blob_sidecar", fmt.Appendf(nil, `{"block_root":"%s","index":"%d","slot":"%d","kzg_commitment":"0x%x","versioned_hash":"0x%x"}`,
				rootHex(root), i, slot, commitment, vh))
		}

		if slot%slotsPerEpoch == 0 {
			g.b.publish("finalized_checkpoint", fmt.Appendf(nil, `{"block":"%s","state":"%s","epoch":"%d","execution_optimistic":false}`,
				rootHex(c.epochBoundaryRoot(epoch-2)), rootHex(hashRoot(20, epoch-2)), epoch-2))
		}
	}
}

type server struct {
	c      *chain
	b      *broker
	enr    string
	peerID string
	spec   []byte

	forkSchedule []byte

	failMu sync.RWMutex
	fail   map[string]int

	refused              map[string]*atomic.Uint64
	lighthouseForkChoice bool
}

func (s *server) failure(path string) (int, bool) {
	s.failMu.RLock()
	defer s.failMu.RUnlock()

	for prefix, status := range s.fail {
		if strings.HasPrefix(path, prefix) {
			return status, true
		}
	}

	return 0, false
}

func writeJSON(w http.ResponseWriter, body []byte) {
	w.Header().Set("Content-Type", "application/json")
	_, _ = w.Write(body)
}

func notFound(w http.ResponseWriter, msg string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusNotFound)
	_, _ = fmt.Fprintf(w, `{"code":404,"message":%q}`, msg)
}

func lastSegment(path string) string {
	return path[strings.LastIndex(path, "/")+1:]
}

func (s *server) events(w http.ResponseWriter, r *http.Request) {
	var topics []string
	for _, t := range r.URL.Query()["topics"] {
		topics = append(topics, strings.Split(t, ",")...)
	}

	for _, t := range topics {
		if c, refused := s.refused[t]; refused {
			c.Add(1)
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusBadRequest)
			_, _ = fmt.Fprintf(w, `{"code":400,"message":"Invalid topics value: %s"}`, t)

			return
		}
	}

	flusher, ok := w.(http.Flusher)
	if !ok {
		http.Error(w, "streaming unsupported", http.StatusInternalServerError)

		return
	}

	sub := newSubscriber()
	rc := http.NewResponseController(w)

	var replay [][]byte

	s.b.mu.Lock()
	kick := s.b.kick
	for _, t := range topics {
		if _, known := s.b.subs[t]; !known {
			s.b.subs[t] = map[*subscriber]struct{}{}
		}

		s.b.subs[t][sub] = struct{}{}

		if n := int(s.b.replay.Load()); n > 0 {
			r := s.b.recent[t]
			replay = append(replay, r[max(len(r)-n, 0):]...)
		}

		s.b.add(s.b.subscribes, t, 1)

		if c, ok := s.b.subscribed[t]; ok {
			c.Store(true)
		}
	}
	s.b.mu.Unlock()

	defer func() {
		s.b.mu.Lock()
		for _, t := range topics {
			delete(s.b.subs[t], sub)
		}
		s.b.mu.Unlock()

		go func() {
			for {
				select {
				case m := <-sub.ch:
					s.b.add(s.b.discarded, topicOf(m), 1)
				case <-time.After(time.Second):
					return
				}
			}
		}()
	}()

	w.Header().Set("Content-Type", "text/event-stream")
	w.Header().Set("Cache-Control", "no-cache")
	w.WriteHeader(http.StatusOK)
	flusher.Flush()

	pending := map[string]uint64{}
	write := func(m []byte) bool {
		if _, err := w.Write(m); err != nil {
			s.b.add(s.b.discarded, topicOf(m), 1)

			return false
		}

		pending[topicOf(m)]++

		return true
	}
	flush := func() bool {
		err := rc.Flush()
		for t, n := range pending {
			if err == nil {
				s.b.add(s.b.written, t, n)
			} else {
				s.b.add(s.b.discarded, t, n)
			}

			delete(pending, t)
		}

		return err == nil
	}

	for _, m := range replay {
		if !write(m) {
			return
		}

		s.b.add(s.b.replayed, topicOf(m), 1)
	}

	if !flush() {
		return
	}

	keepalive := time.NewTicker(10 * time.Second)
	defer keepalive.Stop()

	for {
		select {
		case <-r.Context().Done():
			return
		case <-kick:
			return
		case <-sub.slow:
			return
		case <-keepalive.C:
			if _, err := w.Write([]byte(":\n\n")); err != nil {
				return
			}

			flusher.Flush()
		case msg := <-sub.ch:
			if !write(msg) {
				return
			}

			for n, drained := 1, false; !drained && n < maxFlushBatch; n++ {
				select {
				case m := <-sub.ch:
					if !write(m) {
						return
					}
				default:
					drained = true
				}
			}

			if !flush() {
				return
			}
		}
	}
}

func (s *server) control(w http.ResponseWriter, r *http.Request) {
	if r.Method == http.MethodPost {
		var req struct {
			Rates  map[string]uint64 `json:"rates"`
			Reset  bool              `json:"reset"`
			Open   *bool             `json:"open"`
			Kick   bool              `json:"kick"`
			Replay *int64            `json:"replay"`
			Fail   map[string]int    `json:"fail"`
		}
		if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
			http.Error(w, err.Error(), http.StatusBadRequest)

			return
		}

		for t, v := range req.Rates {
			if rate, ok := s.b.rates[t]; ok {
				rate.Store(v)
			}
		}

		if req.Open != nil {
			s.b.open.Store(*req.Open)
		}

		if req.Replay != nil {
			s.b.replay.Store(min(*req.Replay, maxReplay))
		}

		s.failMu.Lock()
		for prefix, status := range req.Fail {
			if status == 0 {
				delete(s.fail, prefix)
			} else {
				s.fail[prefix] = status
			}
		}
		s.failMu.Unlock()

		if req.Kick {
			s.b.mu.Lock()
			close(s.b.kick)
			s.b.kick = make(chan struct{})
			s.b.mu.Unlock()
		}

		if req.Reset {
			for _, m := range []map[string]*atomic.Uint64{s.b.sent, s.b.dropped, s.b.written, s.b.missed, s.b.discarded, s.b.subscribes, s.b.replayed, s.b.slowCloses} {
				for _, c := range m {
					c.Store(0)
				}
			}
		}
	}

	out := map[string]any{}
	rates, sent, dropped, subs := map[string]uint64{}, map[string]uint64{}, map[string]uint64{}, map[string]int{}

	s.b.mu.RLock()
	for _, t := range rateTopics {
		rates[t] = s.b.rates[t].Load()
		sent[t] = s.b.sent[t].Load()
		dropped[t] = s.b.dropped[t].Load()
		subs[t] = len(s.b.subs[t])
	}
	s.b.mu.RUnlock()

	out["rates"], out["sent"], out["dropped"], out["subscribers"] = rates, sent, dropped, subs

	load := func(m map[string]*atomic.Uint64) map[string]uint64 {
		o := map[string]uint64{}
		for t, c := range m {
			if v := c.Load(); v > 0 {
				o[t] = v
			}
		}

		return o
	}
	out["written"], out["missed"], out["discarded"] = load(s.b.written), load(s.b.missed), load(s.b.discarded)
	out["subscribes"], out["replayed"] = load(s.b.subscribes), load(s.b.replayed)
	out["slow_closes"] = load(s.b.slowCloses)
	out["replay"] = s.b.replay.Load()

	s.failMu.RLock()
	out["fail"] = maps.Clone(s.fail)
	s.failMu.RUnlock()
	out["open"] = s.b.open.Load()
	out["slot"] = s.c.currentSlot()
	out["refused"] = load(s.refused)

	body, _ := json.Marshal(out)
	writeJSON(w, body)
}

// lighthouseForkChoiceJSON is Lighthouse's v1 fork choice: a null parent root on the oldest node, its own
// extra_data with null unrealized checkpoints on some nodes and a null best child and descendant on the
// head, and no top-level extra_data.
func (s *server) lighthouseForkChoiceJSON() []byte {
	c := s.c
	head := c.currentSlot()
	epoch := head / slotsPerEpoch
	optional := func(root phase0.Root, present bool) string {
		if !present {
			return "null"
		}

		return strconv.Quote(rootHex(root))
	}
	buf := []byte(`{"justified_checkpoint":`)
	buf = c.checkpointJSON(buf, epoch-1)
	buf = append(buf, `,"finalized_checkpoint":`...)
	buf = c.checkpointJSON(buf, epoch-2)
	buf = append(buf, `,"fork_choice_nodes":[`...)

	for slot := head - 64; slot <= head; slot++ {
		if slot != head-64 {
			buf = append(buf, ',')
		}

		unrealized := slot%3 != 0
		unrealizedEpoch := "null"
		if unrealized {
			unrealizedEpoch = strconv.Quote(strconv.FormatUint(epoch-1, 10))
		}

		buf = fmt.Appendf(buf, `{"slot":"%d","block_root":"%s","parent_root":%s,"justified_epoch":"%d","finalized_epoch":"%d","weight":"%d","validity":"valid","execution_block_hash":"%s","extra_data":{"target_root":"%s","justified_root":"%s","finalized_root":"%s","unrealized_justified_root":%s,"unrealized_finalized_root":%s,"unrealized_justified_epoch":%s,"unrealized_finalized_epoch":%s,"execution_status":"valid","best_child":%s,"best_descendant":%s}}`,
			slot, rootHex(c.slotRoot(slot)), optional(c.slotRoot(slot-1), slot != head-64), epoch-1, epoch-2, (head-slot+1)*32_000_000_000_000,
			rootHex(hashRoot(18, slot)), rootHex(c.epochBoundaryRoot(slot/slotsPerEpoch)), rootHex(c.epochBoundaryRoot(epoch-1)), rootHex(c.epochBoundaryRoot(epoch-2)),
			optional(c.epochBoundaryRoot(epoch-1), unrealized), optional(c.epochBoundaryRoot(epoch-2), unrealized), unrealizedEpoch, unrealizedEpoch,
			optional(c.slotRoot(slot+1), slot != head), optional(c.slotRoot(head), slot != head))
	}

	return append(buf, `]}`...)
}

func (s *server) forkChoice() []byte {
	if s.lighthouseForkChoice {
		return s.lighthouseForkChoiceJSON()
	}

	c := s.c
	head := c.currentSlot()
	epoch := head / slotsPerEpoch
	buf := []byte(`{"justified_checkpoint":`)
	buf = c.checkpointJSON(buf, epoch-1)
	buf = append(buf, `,"finalized_checkpoint":`...)
	buf = c.checkpointJSON(buf, epoch-2)
	buf = append(buf, `,"fork_choice_nodes":[`...)

	for slot := head - 64; slot <= head; slot++ {
		if slot != head-64 {
			buf = append(buf, ',')
		}

		buf = fmt.Appendf(buf, `{"slot":"%d","block_root":"%s","parent_root":"%s","justified_epoch":"%d","finalized_epoch":"%d","weight":"%d","validity":"VALID","execution_block_hash":"%s","extra_data":{"state_root":"%s","justified_root":"%s","unrealised_justified_epoch":"%d","balance":"%d"}}`,
			slot, rootHex(c.slotRoot(slot)), rootHex(c.slotRoot(slot-1)), epoch-1, epoch-2, (head-slot+1)*32_000_000_000_000,
			rootHex(hashRoot(5, slot)), rootHex(hashRoot(18, slot)), rootHex(c.epochBoundaryRoot(epoch-1)), epoch-1, 32_000_000_000)
	}

	return append(buf, `],"extra_data":{}}`...)
}

func (s *server) proposerDuties(epoch uint64) []byte {
	buf := fmt.Appendf(nil, `{"dependent_root":"%s","execution_optimistic":false,"data":[`, rootHex(s.c.epochBoundaryRoot(epoch-1)))
	for slot := epoch * slotsPerEpoch; slot < (epoch+1)*slotsPerEpoch; slot++ {
		if slot != epoch*slotsPerEpoch {
			buf = append(buf, ',')
		}

		v := s.c.proposer(slot)
		buf = fmt.Appendf(buf, `{"pubkey":"%s","validator_index":"%d","slot":"%d"}`, pubkey(v), v, slot)
	}

	return append(buf, "]}"...)
}

func randaoReveal(r *http.Request) *phase0.BLSSignature {
	raw, err := hex.DecodeString(strings.TrimPrefix(r.URL.Query().Get("randao_reveal"), "0x"))
	if err != nil || len(raw) != 96 {
		return nil
	}

	var sig phase0.BLSSignature
	copy(sig[:], raw)

	return &sig
}

func (s *server) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	p := r.URL.Path
	c := s.c

	if status, ok := s.failure(p); ok && p != "/control" {
		if status < 0 {
			select {
			case <-r.Context().Done():
			case <-time.After(time.Duration(-status) * time.Second):
			}

			return
		}

		http.Error(w, "injected failure", status)

		return
	}

	switch {
	case p == "/eth/v1/events":
		s.events(w, r)
	case p == "/control":
		s.control(w, r)
	case p == "/eth/v1/node/version":
		writeJSON(w, []byte(`{"data":{"version":"`+nodeVersion+`"}}`))
	case p == "/eth/v1/node/syncing":
		writeJSON(w, fmt.Appendf(nil, `{"data":{"head_slot":"%d","sync_distance":"0","is_syncing":false,"is_optimistic":false,"el_offline":false}}`, c.currentSlot()))
	case p == "/eth/v1/node/health":
		w.WriteHeader(http.StatusOK)
	case p == "/eth/v1/node/identity":
		writeJSON(w, fmt.Appendf(nil, `{"data":{"peer_id":"%s","enr":"%s","p2p_addresses":["/ip4/127.0.0.1/tcp/9000/p2p/%s"],"discovery_addresses":["/ip4/127.0.0.1/udp/9000/p2p/%s"],"metadata":{"seq_number":"1","attnets":"0x0000000000000000","syncnets":"0x00","custody_group_count":"4"}}}`,
			s.peerID, s.enr, s.peerID, s.peerID))
	case p == "/eth/v1/node/peers":
		writeJSON(w, []byte(`{"data":[],"meta":{"count":0}}`))
	case p == "/eth/v1/node/peer_count":
		writeJSON(w, []byte(`{"data":{"disconnected":"0","connecting":"0","connected":"80","disconnecting":"0"}}`))
	case p == "/eth/v1/beacon/genesis":
		writeJSON(w, fmt.Appendf(nil, `{"data":{"genesis_time":"%d","genesis_validators_root":"%s","genesis_fork_version":"0x00000000"}}`, c.genesis.Unix(), mainnetGenesisRoot))
	case p == "/eth/v1/config/spec":
		writeJSON(w, s.spec)
	case p == "/eth/v1/config/deposit_contract":
		writeJSON(w, []byte(`{"data":{"chain_id":"1","address":"0x00000000219ab540356cbb839cbe05303d7705fa"}}`))
	case p == "/eth/v1/config/fork_schedule":
		writeJSON(w, s.forkSchedule)
	case strings.HasPrefix(p, "/eth/v1/beacon/states/") && strings.HasSuffix(p, "/finality_checkpoints"):
		epoch := c.currentSlot() / slotsPerEpoch
		buf := []byte(`{"execution_optimistic":false,"finalized":false,"data":{"previous_justified":`)
		buf = c.checkpointJSON(buf, epoch-2)
		buf = append(buf, `,"current_justified":`...)
		buf = c.checkpointJSON(buf, epoch-1)
		buf = append(buf, `,"finalized":`...)
		buf = c.checkpointJSON(buf, epoch-2)
		writeJSON(w, append(buf, "}}"...))
	case strings.HasPrefix(p, "/eth/v1/beacon/states/") && strings.HasSuffix(p, "/committees"):
		epoch := c.currentSlot() / slotsPerEpoch
		if e := r.URL.Query().Get("epoch"); e != "" {
			epoch, _ = strconv.ParseUint(e, 10, 64)
		}

		writeJSON(w, c.committeesJSON(epoch))
	case strings.HasPrefix(p, "/eth/v1/validator/duties/proposer/"):
		epoch, err := strconv.ParseUint(lastSegment(p), 10, 64)
		if err != nil {
			http.Error(w, "bad epoch", http.StatusBadRequest)

			return
		}

		writeJSON(w, s.proposerDuties(epoch))
	case p == "/eth/v1/validator/attestation_data":
		slot, _ := strconv.ParseUint(r.URL.Query().Get("slot"), 10, 64)
		index, _ := strconv.ParseUint(r.URL.Query().Get("committee_index"), 10, 64)
		writeJSON(w, c.attestationDataJSON([]byte(`{"data":`), slot, index))
		_, _ = w.Write([]byte("}"))
	case strings.HasPrefix(p, "/eth/v3/validator/blocks/"):
		slot, err := strconv.ParseUint(lastSegment(p), 10, 64)
		if err != nil {
			http.Error(w, "bad slot", http.StatusBadRequest)

			return
		}

		if c.fork == "gloas" {
			http.Error(w, "produce_block_v3 is not available from gloas", http.StatusBadRequest)

			return
		}

		proposal := proposalJSON(c.fork, c.buildBlock(slot, randaoReveal(r)))
		w.Header().Set("Eth-Consensus-Version", c.fork)
		w.Header().Set("Eth-Execution-Payload-Blinded", "false")
		w.Header().Set("Eth-Execution-Payload-Value", "12345678901234567")
		w.Header().Set("Eth-Consensus-Block-Value", "23456789012345678")
		writeJSON(w, proposal)
	case strings.HasPrefix(p, "/eth/v4/validator/blocks/"):
		slot, err := strconv.ParseUint(lastSegment(p), 10, 64)
		if err != nil || r.Method != http.MethodPost {
			http.Error(w, "bad request", http.StatusBadRequest)

			return
		}

		if c.fork != "gloas" || r.Header.Get("Eth-Consensus-Version") != "gloas" {
			http.Error(w, "produce_block_v4 is only available from gloas", http.StatusBadRequest)

			return
		}

		proposal, included := proposalV4JSON(slot, c.buildBlock(slot, randaoReveal(r)))
		w.Header().Set("Eth-Consensus-Version", "gloas")
		w.Header().Set("Eth-Execution-Payload-Included", strconv.FormatBool(included))
		writeJSON(w, proposal)
	case p == "/eth/v1/debug/fork_choice":
		writeJSON(w, s.forkChoice())
	case p == "/eth/v2/debug/fork_choice" && s.lighthouseForkChoice:
		w.Header().Set("Content-Type", "application/json")
		w.WriteHeader(http.StatusBadRequest)
		_, _ = w.Write([]byte(`{"code":400,"message":"BAD_REQUEST: unsupported endpoint","stacktraces":[]}`))
	case strings.HasPrefix(p, "/eth/v2/beacon/blocks/"):
		id := lastSegment(p)
		var body []byte

		c.mu.RLock()
		if strings.HasPrefix(id, "0x") {
			raw, err := hex.DecodeString(id[2:])
			if err == nil && len(raw) == 32 {
				body = c.blocks[phase0.Root(raw)]
			}
		} else {
			slot := c.currentSlot()
			if id != "head" {
				slot, _ = strconv.ParseUint(id, 10, 64)
			}

			if root, ok := c.slotRoots[slot]; ok {
				body = c.blocks[root]
			}
		}
		c.mu.RUnlock()

		if body == nil {
			notFound(w, "block not found")

			return
		}

		w.Header().Set("Eth-Consensus-Version", c.fork)
		writeJSON(w, body)
	default:
		log.Printf("unhandled %s %s", r.Method, r.URL.String())
		notFound(w, "not found")
	}
}

const farFutureEpoch = "18446744073709551615"

func forkEpochs(fork string) []string {
	epochs := []string{"0", "74240", "144896", "194048", "269568", "364032", "411392", farFutureEpoch}
	if fork == "fulu" {
		return epochs
	}

	for i := range epochs {
		if i <= forkIndex(fork) {
			epochs[i] = "0"
		} else {
			epochs[i] = farFutureEpoch
		}
	}

	return epochs
}

func forkSchedule(fork string) []byte {
	epochs := forkEpochs(fork)
	buf := []byte(`{"data":[`)

	for i, epoch := range epochs {
		if epoch == farFutureEpoch {
			break
		}

		if i > 0 {
			buf = append(buf, ',')
		}

		buf = fmt.Appendf(buf, `{"previous_version":"0x%02x000000","current_version":"0x%02x000000","epoch":"%s"}`, max(i-1, 0), i, epoch)
	}

	return append(buf, "]}"...)
}

func buildSpec(slotSeconds uint64, fork string) []byte {
	epochs := forkEpochs(fork)

	spec := map[string]string{
		"CONFIG_NAME":                         "mainnet",
		"PRESET_BASE":                         "mainnet",
		"SECONDS_PER_SLOT":                    strconv.FormatUint(slotSeconds, 10),
		"SLOT_DURATION_MS":                    strconv.FormatUint(slotSeconds*1000, 10),
		"SLOTS_PER_EPOCH":                     "32",
		"SECONDS_PER_ETH1_BLOCK":              "14",
		"DEPOSIT_CHAIN_ID":                    "1",
		"DEPOSIT_NETWORK_ID":                  "1",
		"DEPOSIT_CONTRACT_ADDRESS":            "0x00000000219ab540356cbb839cbe05303d7705fa",
		"GENESIS_DELAY":                       "604800",
		"MIN_GENESIS_TIME":                    "1606824000",
		"MIN_GENESIS_ACTIVE_VALIDATOR_COUNT":  "16384",
		"GENESIS_FORK_VERSION":                "0x00000000",
		"ALTAIR_FORK_VERSION":                 "0x01000000",
		"ALTAIR_FORK_EPOCH":                   epochs[1],
		"BELLATRIX_FORK_VERSION":              "0x02000000",
		"BELLATRIX_FORK_EPOCH":                epochs[2],
		"CAPELLA_FORK_VERSION":                "0x03000000",
		"CAPELLA_FORK_EPOCH":                  epochs[3],
		"DENEB_FORK_VERSION":                  "0x04000000",
		"DENEB_FORK_EPOCH":                    epochs[4],
		"ELECTRA_FORK_VERSION":                "0x05000000",
		"ELECTRA_FORK_EPOCH":                  epochs[5],
		"FULU_FORK_VERSION":                   "0x06000000",
		"FULU_FORK_EPOCH":                     epochs[6],
		"GLOAS_FORK_VERSION":                  "0x07000000",
		"GLOAS_FORK_EPOCH":                    epochs[7],
		"MAX_COMMITTEES_PER_SLOT":             "64",
		"TARGET_COMMITTEE_SIZE":               "128",
		"MAX_VALIDATORS_PER_COMMITTEE":        "2048",
		"SHUFFLE_ROUND_COUNT":                 "90",
		"SYNC_COMMITTEE_SIZE":                 "512",
		"EPOCHS_PER_SYNC_COMMITTEE_PERIOD":    "256",
		"MIN_SYNC_COMMITTEE_PARTICIPANTS":     "1",
		"MAX_EFFECTIVE_BALANCE":               "32000000000",
		"MAX_EFFECTIVE_BALANCE_ELECTRA":       "2048000000000",
		"EFFECTIVE_BALANCE_INCREMENT":         "1000000000",
		"MIN_DEPOSIT_AMOUNT":                  "1000000000",
		"EJECTION_BALANCE":                    "16000000000",
		"MIN_ATTESTATION_INCLUSION_DELAY":     "1",
		"MIN_SEED_LOOKAHEAD":                  "1",
		"MAX_SEED_LOOKAHEAD":                  "4",
		"EPOCHS_PER_ETH1_VOTING_PERIOD":       "64",
		"SLOTS_PER_HISTORICAL_ROOT":           "8192",
		"MIN_VALIDATOR_WITHDRAWABILITY_DELAY": "256",
		"SHARD_COMMITTEE_PERIOD":              "256",
		"EPOCHS_PER_HISTORICAL_VECTOR":        "65536",
		"EPOCHS_PER_SLASHINGS_VECTOR":         "8192",
		"HISTORICAL_ROOTS_LIMIT":              "16777216",
		"VALIDATOR_REGISTRY_LIMIT":            "1099511627776",
		"MAX_PROPOSER_SLASHINGS":              "16",
		"MAX_ATTESTER_SLASHINGS":              "2",
		"MAX_ATTESTATIONS":                    "128",
		"MAX_ATTESTER_SLASHINGS_ELECTRA":      "1",
		"MAX_ATTESTATIONS_ELECTRA":            "8",
		"MAX_DEPOSITS":                        "16",
		"MAX_VOLUNTARY_EXITS":                 "16",
		"MAX_BLS_TO_EXECUTION_CHANGES":        "16",
		"MAX_WITHDRAWALS_PER_PAYLOAD":         "16",
		"MAX_BLOB_COMMITMENTS_PER_BLOCK":      "4096",
		"MAX_BLOBS_PER_BLOCK":                 "6",
		"MAX_BLOBS_PER_BLOCK_ELECTRA":         "9",
		"MAX_EXTRA_DATA_BYTES":                "32",
		"MAX_TRANSACTIONS_PER_PAYLOAD":        "1048576",
		"MAX_BYTES_PER_TRANSACTION":           "1073741824",
		"BYTES_PER_LOGS_BLOOM":                "256",
		"TERMINAL_TOTAL_DIFFICULTY":           "58750000000000000000000",
		"DOMAIN_BEACON_PROPOSER":              "0x00000000",
		"DOMAIN_BEACON_ATTESTER":              "0x01000000",
		"DOMAIN_RANDAO":                       "0x02000000",
		"DOMAIN_DEPOSIT":                      "0x03000000",
		"DOMAIN_VOLUNTARY_EXIT":               "0x04000000",
		"DOMAIN_SELECTION_PROOF":              "0x05000000",
		"DOMAIN_AGGREGATE_AND_PROOF":          "0x06000000",
		"DOMAIN_SYNC_COMMITTEE":               "0x07000000",
		"BASE_REWARD_FACTOR":                  "64",
		"INACTIVITY_PENALTY_QUOTIENT":         "67108864",
		"PROPORTIONAL_SLASHING_MULTIPLIER":    "1",
		"CHURN_LIMIT_QUOTIENT":                "65536",
		"MIN_PER_EPOCH_CHURN_LIMIT":           "4",
		"NUMBER_OF_COLUMNS":                   "128",
	}

	// Beacon nodes name no PHASE0_FORK_EPOCH, which leaves go-eth2-client
	// without a current fork on a phase0 chain.
	if fork == "phase0" {
		spec["PHASE0_FORK_EPOCH"] = "0"
	}

	body, _ := json.Marshal(map[string]any{"data": spec})

	return body
}

func nodeIdentity() (string, string) {
	key, err := crypto.HexToECDSA("b71c71a67e1177ad4e901695e1b4b9ee17ae16c6668d313eac2f96dbcda3f291")
	if err != nil {
		log.Fatal(err)
	}

	var rec enr.Record
	rec.Set(enr.IPv4(net.IPv4(127, 0, 0, 1)))
	rec.Set(enr.TCP(9000))
	rec.Set(enr.UDP(9000))

	if err := enode.SignV4(&rec, key); err != nil {
		log.Fatal(err)
	}

	node, err := enode.New(enode.ValidSchemes, &rec)
	if err != nil {
		log.Fatal(err)
	}

	return node.String(), "16Uiu2HAm" + hex.EncodeToString(crypto.CompressPubkey(&key.PublicKey))[:43]
}

func main() {
	addr := flag.String("addr", "127.0.0.1:5052", "listen address")
	slotSeconds := flag.Uint64("slot-seconds", 12, "seconds per slot")
	validators := flag.Uint64("validators", 1_000_000, "active validator count (sets the committee size)")
	rates := flag.String("rates", "", "initial topic rates, e.g. attestation=10,single_attestation=30")
	uniqueAttestations := flag.Bool("unique-attestations", false, "derive the beacon_block_root of every attestation and single_attestation from its sequence number, so no two decorated attestation events are identical")
	seqBase := flag.Uint64("seq-base", 0, "first event sequence number, so a restarted mock does not repeat earlier events")
	fork := flag.String("fork", "fulu", "fork of the served chain: "+strings.Join(forks, ", ")+"; any but fulu activates it and every earlier fork at genesis")
	refuseTopics := flag.String("refuse-topics", "", "comma-separated event topics whose subscription is refused with 400, as Nimbus refuses attestation and blob_sidecar")
	maxPendingEvents := flag.Int("max-pending-events", 0, "close a subscriber whose unwritten events stay at this many for over a second, as Teku's --Xrest-api-max-pending-events (default 250 there) does; 0 never closes")
	lighthouseForkChoice := flag.Bool("lighthouse-fork-choice", false, "serve /eth/v1/debug/fork_choice in Lighthouse's shape, with null roots, and refuse /eth/v2/debug/fork_choice with 400")
	flag.Parse()

	refused := map[string]*atomic.Uint64{}
	for _, t := range strings.Split(*refuseTopics, ",") {
		if t != "" {
			refused[t] = &atomic.Uint64{}
		}
	}

	if forkIndex(*fork) < 0 {
		log.Fatalf("unknown fork %q", *fork)
	}

	committeeSize := *validators / (committeesPerSlot * slotsPerEpoch)
	if committeeSize == 0 {
		committeeSize = 1
	}

	genesis := time.Unix(mainnetGenesisTime, 0)
	if *slotSeconds != 12 {
		genesis = time.Now().Add(-time.Duration(13_000_000**slotSeconds) * time.Second).Truncate(time.Second)
	}

	c := &chain{
		genesis:       genesis,
		slotDuration:  time.Duration(*slotSeconds) * time.Second,
		committeeSize: committeeSize,
		validators:    committeeSize * committeesPerSlot * slotsPerEpoch,
		blocks:        map[phase0.Root][]byte{},
		slotRoots:     map[uint64]phase0.Root{},
		committees:    map[uint64][]byte{},
		fork:          *fork,

		uniqueAttestations: *uniqueAttestations,
	}

	for i := 0; i < signaturePoolSize; i++ {
		ikm := sha256.Sum256(fmt.Appendf(nil, "xatu-bench-key-%d", i))
		sk := blst.KeyGen(ikm[:])
		sig := new(blst.P2Affine).Sign(sk, fmt.Appendf(nil, "xatu-bench-%d", i), []byte("BLS_SIG_BLS12381G2_XMD:SHA-256_SSWU_RO_POP_")).Compress()

		var b [96]byte
		copy(b[:], sig)
		c.sigBytes = append(c.sigBytes, b)
		c.signatures = append(c.signatures, "0x"+hex.EncodeToString(sig))
	}

	cur := c.currentSlot()
	for s := cur - 2*slotsPerEpoch; s <= cur; s++ {
		b := c.buildBlock(s, nil)
		c.addBlock(s, b.root, b.body, true)
	}

	b := newBroker()
	b.maxPending = *maxPendingEvents

	for _, kv := range strings.Split(*rates, ",") {
		if k, v, ok := strings.Cut(kv, "="); ok {
			n, _ := strconv.ParseUint(v, 10, 64)
			if r, known := b.rates[k]; known {
				r.Store(n)
			}
		}
	}

	g := &generator{c: c, b: b}
	g.seq.Store(*seqBase)
	for _, t := range rateTopics {
		go g.runTopic(t)
	}

	go g.runChain()

	enrStr, peerID := nodeIdentity()
	s := &server{c: c, b: b, enr: enrStr, peerID: peerID, spec: buildSpec(*slotSeconds, *fork), forkSchedule: forkSchedule(*fork), fail: map[string]int{}, refused: refused, lighthouseForkChoice: *lighthouseForkChoice}

	log.Printf("mock beacon node on %s (slot %d, committee size %d)", *addr, cur, committeeSize)

	srv := &http.Server{Addr: *addr, Handler: s, ReadHeaderTimeout: 10 * time.Second}
	log.Fatal(srv.ListenAndServe())
}
