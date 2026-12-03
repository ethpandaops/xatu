package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"net/http"
	"slices"
	"strings"

	bitfield "github.com/OffchainLabs/go-bitfield"
	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/rlp"
	"github.com/ethpandaops/go-eth2-client/spec/altair"
	"github.com/ethpandaops/go-eth2-client/spec/bellatrix"
	"github.com/ethpandaops/go-eth2-client/spec/capella"
	"github.com/ethpandaops/go-eth2-client/spec/deneb"
	"github.com/ethpandaops/go-eth2-client/spec/electra"
	"github.com/ethpandaops/go-eth2-client/spec/gloas"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/holiman/uint256"
)

const (
	ptcSize         = 512
	gloasBuilders   = 8
	ptcWindowLength = 3 * slotsPerEpoch
)

func (c *chain) withheld(slot uint64) bool {
	return c.fork(slot) == forkGloas && slot%13 == 6 && !c.missed(slot)
}

func elHash(slot uint64) phase0.Hash32 {
	return phase0.Hash32(hashU64("el", slot))
}

func (c *chain) revealedParentHash(slot uint64) phase0.Hash32 {
	for p := slot; p > c.anchorSlot; {
		p--
		if !c.missed(p) && !c.withheld(p) {
			return elHash(p)
		}
	}

	return elHash(c.anchorSlot - 1)
}

type balStorageWrite struct {
	Index uint32
	Value *uint256.Int
}

type balSlotChanges struct {
	Slot    *uint256.Int
	Changes []balStorageWrite
}

type balBalanceChange struct {
	Index   uint32
	Balance *uint256.Int
}

type balNonceChange struct {
	Index uint32
	Nonce uint64
}

type balCodeChange struct {
	Index uint32
	Code  []byte
}

// RLP layout of go-ethereum's bal.AccountAccess.
type balAccount struct {
	Address        common.Address
	StorageChanges []balSlotChanges
	StorageReads   []*uint256.Int
	BalanceChanges []balBalanceChange
	NonceChanges   []balNonceChange
	CodeChanges    []balCodeChange
}

func balValue(vals ...uint64) *uint256.Int {
	switch mix(vals...) % 4 {
	case 0:
		return uint256.NewInt(0)
	case 1:
		h := hashU64("bal-big", vals...)

		return new(uint256.Int).SetBytes(h[:])
	default:
		return uint256.NewInt(mix(append(vals, 1)...) % 1_000_000_000_000)
	}
}

func (c *chain) blockAccessList(slot uint64) []byte {
	if slot%17 == 0 {
		return []byte{}
	}

	n := 2 + mix(50, slot)%5
	accounts := make([]balAccount, 0, n)

	for j := range n {
		var addr common.Address

		h := hashU64("bal-addr", slot, j)
		copy(addr[:], h[:20])

		a := balAccount{Address: addr, StorageChanges: []balSlotChanges{}, StorageReads: []*uint256.Int{}, BalanceChanges: []balBalanceChange{}, NonceChanges: []balNonceChange{}, CodeChanges: []balCodeChange{}}

		if mix(51, slot, j)%5 != 0 {
			for k := range mix(52, slot, j) % 3 {
				sc := balSlotChanges{Slot: uint256.NewInt(mix(53, slot, j, k) % 100)}
				for w := range 1 + mix(54, slot, j, k)%2 {
					sc.Changes = append(sc.Changes, balStorageWrite{Index: uint32(1 + w + k), Value: balValue(55, slot, j, k, w)})
				}

				a.StorageChanges = append(a.StorageChanges, sc)
			}

			for k := range mix(56, slot, j) % 3 {
				a.StorageReads = append(a.StorageReads, uint256.NewInt(100+mix(57, slot, j, k)%100))
			}

			for k := range mix(58, slot, j) % 2 {
				a.BalanceChanges = append(a.BalanceChanges, balBalanceChange{Index: uint32(k), Balance: balValue(59, slot, j, k)})
			}

			if mix(60, slot, j)%3 == 0 {
				a.NonceChanges = append(a.NonceChanges, balNonceChange{Index: 1, Nonce: mix(61, slot, j) % 10_000})
			}

			if mix(62, slot, j)%7 == 0 {
				a.CodeChanges = append(a.CodeChanges, balCodeChange{Index: 2, Code: hashBytes("bal-code", slot, j)[:10+mix(63, slot, j)%20]})
			}
		}

		accounts = append(accounts, a)
	}

	slices.SortFunc(accounts, func(x, y balAccount) int { return bytes.Compare(x.Address[:], y.Address[:]) })

	out, err := rlp.EncodeToBytes(accounts)
	if err != nil {
		panic(err)
	}

	return out
}

func (c *chain) envelopeRequests(slot uint64, requests *electra.ExecutionRequests) *gloas.ExecutionRequests {
	out := &gloas.ExecutionRequests{
		Deposits:        requests.Deposits,
		Withdrawals:     requests.Withdrawals,
		Consolidations:  requests.Consolidations,
		BuilderDeposits: []*gloas.BuilderDepositRequest{},
		BuilderExits:    []*gloas.BuilderExitRequest{},
	}

	if slot%4 == 1 {
		for i := range 1 + slot%8/4 {
			wc := hashU64("builder-wc", slot, i)
			wc[0] = 0x03
			out.BuilderDeposits = append(out.BuilderDeposits, &gloas.BuilderDepositRequest{Pubkey: c.pubkey(5_000_000 + slot*2 + i), WithdrawalCredentials: wc[:], Amount: phase0.Gwei(1_000_000_000 * (1 + mix(64, slot, i)%50)), Signature: c.pools.sigs[(slot+i+11)%uint64(len(c.pools.sigs))]})
		}
	}

	if slot%6 == 2 {
		out.BuilderExits = append(out.BuilderExits, &gloas.BuilderExitRequest{SourceAddress: c.pools.addresses[(slot+3)%uint64(len(c.pools.addresses))], Pubkey: c.pubkey(5_000_000 + mix(65, slot)%gloasBuilders)})
	}

	return out
}

func (c *chain) gloasBody(slot uint64, eb *electra.BeaconBlockBody, payload *deneb.ExecutionPayload) *body {
	atts := make([]*gloas.Attestation, 0, len(eb.Attestations))
	for k, a := range eb.Attestations {
		data := *a.Data
		data.Index = phase0.CommitteeIndex(mix(46, slot, uint64(k)) % 2)
		atts = append(atts, &gloas.Attestation{AggregationBits: a.AggregationBits, Data: &data, Signature: a.Signature, CommitteeBits: a.CommitteeBits})
	}

	slashings := make([]*gloas.AttesterSlashing, 0, len(eb.AttesterSlashings))
	for _, s := range eb.AttesterSlashings {
		indexed := func(a *electra.IndexedAttestation) *gloas.IndexedAttestation {
			return &gloas.IndexedAttestation{AttestingIndices: a.AttestingIndices, Data: a.Data, Signature: a.Signature}
		}
		slashings = append(slashings, &gloas.AttesterSlashing{Attestation1: indexed(s.Attestation1), Attestation2: indexed(s.Attestation2)})
	}

	requests := c.envelopeRequests(slot, eb.ExecutionRequests)

	requestsRoot, err := requests.HashTreeRoot()
	if err != nil {
		panic(err)
	}

	builder := gloas.BuilderIndex(mix(40, slot) % gloasBuilders)
	bid := &gloas.ExecutionPayloadBid{
		ParentBlockHash:       c.revealedParentHash(slot),
		ParentBlockRoot:       hashU64("bid-parent-root", slot),
		BlockHash:             elHash(slot),
		PrevRandao:            payload.PrevRandao,
		FeeRecipient:          payload.FeeRecipient,
		GasLimit:              payload.GasLimit,
		BuilderIndex:          builder,
		Slot:                  phase0.Slot(slot),
		Value:                 phase0.Gwei(mix(41, slot) % 100_000_000),
		ExecutionPayment:      phase0.Gwei(mix(42, slot) % 3 * 1_000_000),
		BlobKZGCommitments:    eb.BlobKZGCommitments,
		ExecutionRequestsRoot: requestsRoot,
	}

	var payloadAtts []*gloas.PayloadAttestation

	if slot > 0 {
		for i := range mix(43, slot) % 5 {
			bits := bitfield.Bitvector512(make([]byte, ptcSize/8))
			for b := range uint64(ptcSize) {
				if mix(44, slot, i, b)%4 != 0 {
					bits.SetBitAt(b, true)
				}
			}

			payloadAtts = append(payloadAtts, &gloas.PayloadAttestation{
				AggregationBits: bits,
				Data:            &gloas.PayloadAttestationData{BeaconBlockRoot: hashU64("ptc-vote", slot-1), Slot: phase0.Slot(slot - 1), PayloadPresent: !c.withheld(slot-1) && i != 3, BlobDataAvailable: mix(45, slot, i)%3 != 0},
				Signature:       c.pools.sigs[(slot+i+21)%uint64(len(c.pools.sigs))],
			})
		}
	}

	gb := &gloas.BeaconBlockBody{
		RANDAOReveal: eb.RANDAOReveal, ETH1Data: eb.ETH1Data, Graffiti: eb.Graffiti,
		ProposerSlashings: eb.ProposerSlashings, AttesterSlashings: slashings, Attestations: atts,
		Deposits: eb.Deposits, VoluntaryExits: eb.VoluntaryExits, SyncAggregate: eb.SyncAggregate,
		BLSToExecutionChanges:     eb.BLSToExecutionChanges,
		SignedExecutionPayloadBid: &gloas.SignedExecutionPayloadBid{Message: bid, Signature: c.pools.sigs[(slot+13)%uint64(len(c.pools.sigs))]},
		PayloadAttestations:       payloadAtts,
		ParentExecutionRequests:   c.envelopeRequests(slot-1, &electra.ExecutionRequests{}),
	}

	withdrawals := make([]*capella.Withdrawal, 0, len(payload.Withdrawals))
	for i, w := range payload.Withdrawals {
		w := *w
		if i == 0 && slot%2 == 0 {
			w.ValidatorIndex |= 1 << 40
		}

		withdrawals = append(withdrawals, &w)
	}

	envelope := &gloas.ExecutionPayloadEnvelope{
		Payload: &gloas.ExecutionPayload{
			ParentHash: c.revealedParentHash(slot), FeeRecipient: payload.FeeRecipient, StateRoot: payload.StateRoot,
			ReceiptsRoot: payload.ReceiptsRoot, LogsBloom: payload.LogsBloom, PrevRandao: payload.PrevRandao,
			BlockNumber: payload.BlockNumber, GasLimit: payload.GasLimit, GasUsed: payload.GasUsed, Timestamp: payload.Timestamp,
			ExtraData: payload.ExtraData, BaseFeePerGas: payload.BaseFeePerGas, BlockHash: elHash(slot),
			Transactions: payload.Transactions, Withdrawals: withdrawals, BlobGasUsed: payload.BlobGasUsed,
			ExcessBlobGas: payload.ExcessBlobGas, BlockAccessList: c.blockAccessList(slot), SlotNumber: slot,
		},
		ExecutionRequests: requests,
		BuilderIndex:      builder,
	}

	return &body{fork: forkGloas, gloas: gb, envelope: envelope}
}

func (s *server) handleEnvelope(w http.ResponseWriter, r *http.Request) {
	s.count("execution_payload_envelope")

	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "block not found")

		return
	}

	header, root, ok := s.c.header(slot)
	if !ok || s.c.fork(slot) != forkGloas || s.c.withheld(slot) || (s.missingEnvelope != 0 && slot == s.missingEnvelope) {
		notFound(w, "execution payload envelope not found")

		return
	}

	envelope := s.c.buildBody(slot).envelope
	envelope.BeaconBlockRoot = root
	envelope.ParentBeaconBlockRoot = header.ParentRoot
	signed := &gloas.SignedExecutionPayloadEnvelope{Message: envelope, Signature: s.c.pools.sigs[(slot+17)%uint64(len(s.c.pools.sigs))]}

	if strings.Contains(r.Header.Get("Accept"), "application/octet-stream") {
		out, err := signed.MarshalSSZ()
		if err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)

			return
		}

		w.Header().Set("Content-Type", "application/octet-stream")
		w.Header().Set("Eth-Consensus-Version", string(forkGloas))
		_, _ = w.Write(out)

		return
	}

	data, err := json.Marshal(signed)
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)

		return
	}

	writeJSON(w, string(forkGloas), []byte(fmt.Sprintf(`{"version":%q,"execution_optimistic":false,"finalized":true,"data":%s}`, forkGloas, data)))
}

func (c *chain) gloasState(slot uint64) *gloas.BeaconState {
	epoch := slot / slotsPerEpoch
	n := c.validators
	validators := make([]*phase0.Validator, n)
	balances := make([]phase0.Gwei, n)

	for i := range n {
		validators[i], balances[i] = c.validator(i)
	}

	sync := func(epoch uint64) *altair.SyncCommittee {
		members := c.syncCommittee(epoch)
		keys := make([]phase0.BLSPubKey, len(members))

		for i, m := range members {
			keys[i] = c.pubkey(uint64(m))
		}

		return &altair.SyncCommittee{Pubkeys: keys, AggregatePubkey: c.pubkey(0)}
	}

	builders := make([]*gloas.Builder, gloasBuilders)
	for i := range uint64(gloasBuilders) {
		withdrawable := phase0.Epoch(farFutureEpoch)
		if i == 5 {
			withdrawable = phase0.Epoch(c.gloasEpoch + 3)
		}

		builders[i] = &gloas.Builder{
			PublicKey: c.pubkey(5_000_000 + i), Version: uint8(i % 2), ExecutionAddress: c.pools.addresses[i],
			Balance: phase0.Gwei(1_000_000_000*(i+1) + mix(66, epoch, i)%1_000_000), DepositEpoch: phase0.Epoch(c.gloasEpoch + i), WithdrawableEpoch: withdrawable,
		}
	}

	payments := make([]*gloas.BuilderPendingPayment, 2*slotsPerEpoch)
	for k := range uint64(2 * slotsPerEpoch) {
		paymentSlot := (epoch-1)*slotsPerEpoch + k
		if mix(67, paymentSlot)%3 == 0 {
			payments[k] = &gloas.BuilderPendingPayment{Withdrawal: &gloas.BuilderPendingWithdrawal{}}

			continue
		}

		payments[k] = &gloas.BuilderPendingPayment{
			Weight:        phase0.Gwei(mix(68, paymentSlot) % 64_000_000_000),
			Withdrawal:    &gloas.BuilderPendingWithdrawal{FeeRecipient: c.pools.addresses[paymentSlot%uint64(len(c.pools.addresses))], Amount: phase0.Gwei(mix(69, paymentSlot) % 100_000_000), BuilderIndex: gloas.BuilderIndex(mix(40, paymentSlot) % gloasBuilders)},
			ProposerIndex: phase0.ValidatorIndex(c.proposer(paymentSlot)),
		}
	}

	withdrawals := []*gloas.BuilderPendingWithdrawal{}
	for i := range mix(70, epoch) % 6 {
		withdrawals = append(withdrawals, &gloas.BuilderPendingWithdrawal{FeeRecipient: c.pools.addresses[(epoch+i)%uint64(len(c.pools.addresses))], Amount: phase0.Gwei(1_000_000 + mix(71, epoch, i)%1_000_000_000), BuilderIndex: gloas.BuilderIndex(i % gloasBuilders)})
	}

	availability := make([]byte, 8192/8)
	for t := slot - min(slot, 8191); t <= slot; t++ {
		if c.missed(t) || c.withheld(t) {
			continue
		}

		availability[(t%8192)/8] |= 1 << (t % 8)
	}

	window := make([][]phase0.ValidatorIndex, ptcWindowLength)
	for w := range uint64(ptcWindowLength) {
		ptcSlot := (epoch-1)*slotsPerEpoch + w
		window[w] = make([]phase0.ValidatorIndex, ptcSize)

		for i := range uint64(ptcSize) {
			window[w][i] = phase0.ValidatorIndex(mix(72, ptcSlot, i) % n)
		}
	}

	latest := c.slotAtOrBefore(slot)
	cp := &phase0.Checkpoint{Epoch: phase0.Epoch(max(epoch, 2) - 2), Root: c.blockRootAtOrBefore((max(epoch, 2) - 2) * slotsPerEpoch)}
	participation := make([]altair.ParticipationFlags, n)

	return &gloas.BeaconState{
		GenesisTime: uint64(c.genesisTime.Unix()), GenesisValidatorsRoot: hashU64("genesis-validators-root", c.chainID), Slot: phase0.Slot(slot),
		Fork:              &phase0.Fork{PreviousVersion: phase0.Version{6}, CurrentVersion: phase0.Version{7}, Epoch: phase0.Epoch(c.gloasEpoch)},
		LatestBlockHeader: &phase0.BeaconBlockHeader{Slot: phase0.Slot(latest), ProposerIndex: phase0.ValidatorIndex(c.proposer(latest)), BodyRoot: hashU64("body", latest)},
		BlockRoots:        roots(8192), StateRoots: roots(8192), HistoricalRoots: []phase0.Root{},
		ETH1Data: &phase0.ETH1Data{DepositRoot: hashU64("deposit-root", 0), BlockHash: hashBytes("eth1", 0)}, ETH1DataVotes: []*phase0.ETH1Data{},
		Validators: validators, Balances: balances, RANDAOMixes: roots(65536), Slashings: make([]phase0.Gwei, 8192),
		PreviousEpochParticipation: participation, CurrentEpochParticipation: participation, JustificationBits: bitfield.NewBitvector4(),
		PreviousJustifiedCheckpoint: cp, CurrentJustifiedCheckpoint: cp, FinalizedCheckpoint: cp, InactivityScores: make([]uint64, n),
		CurrentSyncCommittee: sync(epoch), NextSyncCommittee: sync(epoch + epochsPerSyncPeriod), LatestBlockHash: c.revealedParentHash(slot + 1),
		HistoricalSummaries: []*capella.HistoricalSummary{}, PendingDeposits: []*electra.PendingDeposit{},
		PendingPartialWithdrawals: []*electra.PendingPartialWithdrawal{}, PendingConsolidations: []*electra.PendingConsolidation{},
		ProposerLookahead: make([]phase0.ValidatorIndex, 2*slotsPerEpoch), Builders: builders, ExecutionPayloadAvailability: availability,
		BuilderPendingPayments: payments, BuilderPendingWithdrawals: withdrawals,
		LatestExecutionPayloadBid:  &gloas.ExecutionPayloadBid{BlockHash: elHash(latest), FeeRecipient: bellatrix.ExecutionAddress{}, BlobKZGCommitments: []deneb.KZGCommitment{}},
		PayloadExpectedWithdrawals: []*capella.Withdrawal{}, PTCWindow: window,
	}
}

func (s *server) handleBlobs(w http.ResponseWriter, r *http.Request) {
	s.count("blobs")

	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "block not found")

		return
	}

	if _, _, ok := s.c.header(slot); !ok || s.c.withheld(slot) {
		notFound(w, "blobs not found")

		return
	}

	p := s.c.pools
	n := s.c.blobCount(slot)
	start := int(mix(5, slot) % uint64(len(p.blobs)))

	if strings.Contains(r.Header.Get("Accept"), "application/octet-stream") {
		out := make([]byte, 0, n*blobSize)
		for i := range n {
			out = append(out, p.blobs[(start+i)%len(p.blobs)].blob[:]...)
		}

		writeBlobSidecars(w, string(s.c.fork(slot)), out, true)

		return
	}

	blobs := make([]string, n)
	for i := range n {
		blobs[i] = hexs(p.blobs[(start+i)%len(p.blobs)].blob[:])
	}

	writeData(w, string(s.c.fork(slot)), blobs)
}
