package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"strings"

	bitfield "github.com/OffchainLabs/go-bitfield"
	"github.com/ethpandaops/go-eth2-client/spec/altair"
	"github.com/ethpandaops/go-eth2-client/spec/capella"
	"github.com/ethpandaops/go-eth2-client/spec/deneb"
	"github.com/ethpandaops/go-eth2-client/spec/electra"
	"github.com/ethpandaops/go-eth2-client/spec/fulu"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	"github.com/holiman/uint256"
)

func (c *chain) validator(i uint64) (*phase0.Validator, phase0.Gwei) {
	wc := hashU64("wc", i)
	wc[0] = 1
	v := &phase0.Validator{
		PublicKey:                  c.pubkey(i),
		WithdrawalCredentials:      wc[:],
		EffectiveBalance:           32_000_000_000,
		Slashed:                    i%997 == 3,
		ActivationEligibilityEpoch: 0,
		ActivationEpoch:            0,
		ExitEpoch:                  phase0.Epoch(farFutureEpoch),
		WithdrawableEpoch:          phase0.Epoch(farFutureEpoch),
	}

	balance := phase0.Gwei(32_000_000_000 + mix(20, i)%100_000_000)

	switch i % 97 {
	case 5:
		v.ExitEpoch, v.WithdrawableEpoch = 20, 276
	case 6:
		v.ExitEpoch, v.WithdrawableEpoch = 10, 30
		balance = 0
	case 7:
		v.ExitEpoch, v.WithdrawableEpoch = 1_000_000, 1_000_256
	}

	return v, balance
}

func validatorStatus(v *phase0.Validator, balance phase0.Gwei, epoch uint64) string {
	switch {
	case uint64(v.ActivationEpoch) > epoch:
		return "pending_queued"
	case uint64(v.ExitEpoch) == farFutureEpoch:
		return "active_ongoing"
	case uint64(v.ExitEpoch) > epoch:
		if v.Slashed {
			return "active_slashed"
		}

		return "active_exiting"
	case uint64(v.WithdrawableEpoch) > epoch:
		if v.Slashed {
			return "exited_slashed"
		}

		return "exited_unslashed"
	case balance == 0:
		return "withdrawal_done"
	default:
		return "withdrawal_possible"
	}
}

func roots(n int) []phase0.Root { return make([]phase0.Root, n) }

func (s *server) handleState(w http.ResponseWriter, r *http.Request) {
	s.count("state")

	slot, ok := s.resolveSlot(r.PathValue("state"))
	if !ok {
		notFound(w, "state not found")

		return
	}

	if fork := s.c.fork(slot); fork == forkPhase0 || fork == forkGloas {
		s.writeSSZState(w, r, slot, fork)

		return
	}

	key := fmt.Sprintf("state/%d", slot)
	if cached, found := s.misc.Get(key); found {
		writeJSON(w, string(s.c.fork(slot)), cached)

		return
	}

	c := s.c
	n := c.validators
	validators := make([]*phase0.Validator, n)
	balances := make([]phase0.Gwei, n)
	participation := make([]altair.ParticipationFlags, n)
	inactivity := make([]uint64, n)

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

	epoch := slot / slotsPerEpoch
	gvr := hashU64("genesis-validators-root", c.chainID)
	header := &phase0.BeaconBlockHeader{Slot: phase0.Slot(slot), StateRoot: c.stateRoot(slot)}
	cp := &phase0.Checkpoint{Epoch: phase0.Epoch(max(epoch, 2) - 2), Root: c.blockRootAtOrBefore((max(epoch, 2) - 2) * slotsPerEpoch)}
	elHeader := &deneb.ExecutionPayloadHeader{BaseFeePerGas: uint256.NewInt(7_000_000_000), ExtraData: []byte{}}
	fork := &phase0.Fork{PreviousVersion: phase0.Version{4}, CurrentVersion: phase0.Version{5}, Epoch: phase0.Epoch(c.electraEpoch)}
	eth1 := &phase0.ETH1Data{DepositRoot: hashU64("deposit-root", 0), BlockHash: hashBytes("eth1", 0)}

	var (
		state   any
		version = string(c.fork(slot))
	)

	switch c.fork(slot) {
	case forkDeneb:
		state = &deneb.BeaconState{
			GenesisTime: uint64(c.genesisTime.Unix()), GenesisValidatorsRoot: gvr, Slot: phase0.Slot(slot), Fork: fork,
			LatestBlockHeader: header, BlockRoots: roots(8192), StateRoots: roots(8192), HistoricalRoots: []phase0.Root{},
			ETH1Data: eth1, ETH1DataVotes: []*phase0.ETH1Data{}, Validators: validators, Balances: balances,
			RANDAOMixes: roots(65536), Slashings: make([]phase0.Gwei, 8192),
			PreviousEpochParticipation: participation, CurrentEpochParticipation: participation,
			JustificationBits: bitfield.NewBitvector4(), PreviousJustifiedCheckpoint: cp, CurrentJustifiedCheckpoint: cp, FinalizedCheckpoint: cp,
			InactivityScores: inactivity, CurrentSyncCommittee: sync(epoch), NextSyncCommittee: sync(epoch + epochsPerSyncPeriod),
			LatestExecutionPayloadHeader: elHeader, HistoricalSummaries: []*capella.HistoricalSummary{},
		}
	case forkElectra:
		state = &electra.BeaconState{
			GenesisTime: uint64(c.genesisTime.Unix()), GenesisValidatorsRoot: gvr, Slot: phase0.Slot(slot), Fork: fork,
			LatestBlockHeader: header, BlockRoots: roots(8192), StateRoots: roots(8192), HistoricalRoots: []phase0.Root{},
			ETH1Data: eth1, ETH1DataVotes: []*phase0.ETH1Data{}, Validators: validators, Balances: balances,
			RANDAOMixes: roots(65536), Slashings: make([]phase0.Gwei, 8192),
			PreviousEpochParticipation: participation, CurrentEpochParticipation: participation,
			JustificationBits: bitfield.NewBitvector4(), PreviousJustifiedCheckpoint: cp, CurrentJustifiedCheckpoint: cp, FinalizedCheckpoint: cp,
			InactivityScores: inactivity, CurrentSyncCommittee: sync(epoch), NextSyncCommittee: sync(epoch + epochsPerSyncPeriod),
			LatestExecutionPayloadHeader: elHeader, HistoricalSummaries: []*capella.HistoricalSummary{},
			PendingDeposits: []*electra.PendingDeposit{}, PendingPartialWithdrawals: []*electra.PendingPartialWithdrawal{},
			PendingConsolidations: []*electra.PendingConsolidation{},
		}
	default:
		state = &fulu.BeaconState{
			GenesisTime: uint64(c.genesisTime.Unix()), GenesisValidatorsRoot: gvr, Slot: phase0.Slot(slot), Fork: fork,
			LatestBlockHeader: header, BlockRoots: roots(8192), StateRoots: roots(8192), HistoricalRoots: []phase0.Root{},
			ETH1Data: eth1, ETH1DataVotes: []*phase0.ETH1Data{}, Validators: validators, Balances: balances,
			RANDAOMixes: roots(65536), Slashings: make([]phase0.Gwei, 8192),
			PreviousEpochParticipation: participation, CurrentEpochParticipation: participation,
			JustificationBits: bitfield.NewBitvector4(), PreviousJustifiedCheckpoint: cp, CurrentJustifiedCheckpoint: cp, FinalizedCheckpoint: cp,
			InactivityScores: inactivity, CurrentSyncCommittee: sync(epoch), NextSyncCommittee: sync(epoch + epochsPerSyncPeriod),
			LatestExecutionPayloadHeader: elHeader, HistoricalSummaries: []*capella.HistoricalSummary{},
			PendingDeposits: []*electra.PendingDeposit{}, PendingPartialWithdrawals: []*electra.PendingPartialWithdrawal{},
			PendingConsolidations: []*electra.PendingConsolidation{}, ProposerLookahead: make([]phase0.ValidatorIndex, 64),
		}
	}

	data, err := json.Marshal(state)
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)

		return
	}

	out := append([]byte(fmt.Sprintf(`{"version":%q,"execution_optimistic":false,"finalized":true,"data":`, version)), data...)
	out = append(out, '}')
	s.misc.Add(key, out)
	writeJSON(w, version, out)
}

func (s *server) writeSSZState(w http.ResponseWriter, r *http.Request, slot uint64, fork forkName) {
	ssz := strings.Contains(r.Header.Get("Accept"), "application/octet-stream")
	key := fmt.Sprintf("state/%d/%v", slot, ssz)

	if cached, found := s.misc.Get(key); found {
		writeState(w, string(fork), cached, ssz)

		return
	}

	var state interface {
		MarshalSSZ() ([]byte, error)
	}

	if fork == forkPhase0 {
		state = s.c.phase0State(slot)
	} else {
		state = s.c.gloasState(slot)
	}

	var (
		out []byte
		err error
	)

	if ssz {
		out, err = state.MarshalSSZ()
	} else {
		var data []byte

		data, err = json.Marshal(state)
		out = []byte(fmt.Sprintf(`{"version":%q,"execution_optimistic":false,"finalized":true,"data":%s}`, fork, data))
	}

	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)

		return
	}

	s.misc.Add(key, out)
	writeState(w, string(fork), out, ssz)
}

func writeState(w http.ResponseWriter, version string, body []byte, ssz bool) {
	if !ssz {
		writeJSON(w, version, body)

		return
	}

	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Eth-Consensus-Version", version)
	_, _ = w.Write(body)
}
