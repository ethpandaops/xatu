package main

import (
	"crypto/sha256"
	"encoding/binary"

	bitfield "github.com/OffchainLabs/go-bitfield"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	zcommon "github.com/protolambda/zrnt/eth2/beacon/common"
	"github.com/protolambda/zrnt/eth2/configs"
)

const phase0AttestationDelays = 4

func (c *chain) slotAtOrBefore(slot uint64) uint64 {
	for slot > c.anchorSlot && c.missed(slot) {
		slot--
	}

	return slot
}

func (c *chain) phase0Committees(epoch uint64) [][][]zcommon.ValidatorIndex {
	key := 2_000_000_000 + epoch
	if v, ok := c.phase0Comms.Get(key); ok {
		return v
	}

	bounded := make([]zcommon.BoundedIndex, c.validators)
	for i := range c.validators {
		v, _ := c.validator(i)
		bounded[i] = zcommon.BoundedIndex{Index: zcommon.ValidatorIndex(i), Activation: zcommon.Epoch(v.ActivationEpoch), Exit: zcommon.Epoch(v.ExitEpoch)}
	}

	var buf [44]byte

	copy(buf[:4], zcommon.DOMAIN_BEACON_ATTESTER[:])
	binary.LittleEndian.PutUint64(buf[4:12], epoch)

	seed := zcommon.Root(sha256.Sum256(buf[:]))
	committees := zcommon.NewShufflingEpoch(configs.Mainnet, bounded, seed, zcommon.Epoch(epoch)).Committees
	c.phase0Comms.Add(key, committees)

	return committees
}

func (c *chain) phase0Committee(slot, index uint64) []zcommon.ValidatorIndex {
	return c.phase0Committees(slot / slotsPerEpoch)[slot%slotsPerEpoch][index]
}

func (c *chain) phase0Vote(slot uint64) phase0.Root {
	return hashU64("phase0-vote", c.slotAtOrBefore(slot))
}

func (c *chain) phase0AttestationData(attSlot, index uint64) *phase0.AttestationData {
	epoch := attSlot / slotsPerEpoch
	head := c.phase0Vote(attSlot)

	if mix(32, attSlot, index)%7 == 0 {
		head = hashU64("stale-head", attSlot)
	}

	target := c.phase0Vote(epoch * slotsPerEpoch)
	if mix(33, attSlot, index)%11 == 0 {
		target = hashU64("wrong-target", attSlot)
	}

	return &phase0.AttestationData{
		Slot:            phase0.Slot(attSlot),
		Index:           phase0.CommitteeIndex(index),
		BeaconBlockRoot: head,
		Source:          &phase0.Checkpoint{Epoch: phase0.Epoch(max(epoch, 1) - 1), Root: hashU64("cp", max(epoch, 1)-1)},
		Target:          &phase0.Checkpoint{Epoch: phase0.Epoch(epoch), Root: target},
	}
}

func (c *chain) phase0Attestations(slot uint64) []*phase0.Attestation {
	var atts []*phase0.Attestation

	for d := uint64(1); d <= phase0AttestationDelays && d <= slot; d++ {
		attSlot := slot - d
		committees := c.phase0Committees(attSlot / slotsPerEpoch)[attSlot%slotsPerEpoch]

		for index, committee := range committees {
			bits := bitfield.NewBitlist(uint64(len(committee)))
			for i := range uint64(len(committee)) {
				if mix(31, slot, attSlot, uint64(index), i)%5 != 0 {
					bits.SetBitAt(i, true)
				}
			}

			atts = append(atts, &phase0.Attestation{
				AggregationBits: bits,
				Data:            c.phase0AttestationData(attSlot, uint64(index)),
				Signature:       c.pools.sigs[(slot+uint64(index))%uint64(len(c.pools.sigs))],
			})
		}
	}

	return atts
}

// Empty rather than nil lists, since encoding/json marshals a nil slice as null.
func (c *chain) phase0Body(slot uint64, b *phase0.BeaconBlockBody) *phase0.BeaconBlockBody {
	b.Attestations = append([]*phase0.Attestation{}, c.phase0Attestations(slot)...)
	b.ProposerSlashings = append([]*phase0.ProposerSlashing{}, b.ProposerSlashings...)
	b.AttesterSlashings = append([]*phase0.AttesterSlashing{}, b.AttesterSlashings...)
	b.Deposits = append([]*phase0.Deposit{}, b.Deposits...)
	b.VoluntaryExits = append([]*phase0.SignedVoluntaryExit{}, b.VoluntaryExits...)

	return b
}

func (c *chain) phase0SlashedBy(slot uint64) map[uint64]bool {
	out := map[uint64]bool{}

	for s := c.anchorSlot; s <= slot; s++ {
		if c.missed(s) {
			continue
		}

		if s%200 == 17 && s > 2 {
			out[c.proposer(s-2)] = true
		}

		if s%300 == 29 && s > 3 {
			for i := range uint64(5) {
				out[(mix(13, s)%c.validators+i*31)%c.validators] = true
			}
		}
	}

	return out
}

func (c *chain) phase0PendingAttestations(targetEpoch, slot uint64) []*phase0.PendingAttestation {
	out := []*phase0.PendingAttestation{}

	for b := targetEpoch * slotsPerEpoch; b <= slot; b++ {
		if b < c.anchorSlot || c.missed(b) {
			continue
		}

		for _, att := range c.phase0Attestations(b) {
			if uint64(att.Data.Slot)/slotsPerEpoch != targetEpoch {
				continue
			}

			out = append(out, &phase0.PendingAttestation{
				AggregationBits: att.AggregationBits,
				Data:            att.Data,
				InclusionDelay:  phase0.Slot(b - uint64(att.Data.Slot)),
				ProposerIndex:   phase0.ValidatorIndex(c.proposer(b)),
			})
		}
	}

	return out
}

func (c *chain) phase0State(slot uint64) *phase0.BeaconState {
	epoch := slot / slotsPerEpoch
	slashed := c.phase0SlashedBy(slot)
	validators := make([]*phase0.Validator, c.validators)
	balances := make([]phase0.Gwei, c.validators)

	for i := range c.validators {
		validators[i], balances[i] = c.validator(i)
		validators[i].Slashed = slashed[i]
	}

	blockRoots := roots(8192)
	for s := uint64(0); s < slot && s < 8192; s++ {
		blockRoots[s] = c.phase0Vote(s)
	}

	latest := c.slotAtOrBefore(slot)
	cp := &phase0.Checkpoint{Epoch: 0, Root: c.phase0Vote(0)}

	var previous []*phase0.PendingAttestation
	if epoch > 0 {
		previous = c.phase0PendingAttestations(epoch-1, slot)
	}

	return &phase0.BeaconState{
		GenesisTime:                 uint64(c.genesisTime.Unix()),
		GenesisValidatorsRoot:       hashU64("genesis-validators-root", c.chainID),
		Slot:                        phase0.Slot(slot),
		Fork:                        &phase0.Fork{},
		LatestBlockHeader:           &phase0.BeaconBlockHeader{Slot: phase0.Slot(latest), ProposerIndex: phase0.ValidatorIndex(c.proposer(latest)), BodyRoot: hashU64("body", latest)},
		BlockRoots:                  blockRoots,
		StateRoots:                  roots(8192),
		HistoricalRoots:             []phase0.Root{},
		ETH1Data:                    &phase0.ETH1Data{DepositRoot: hashU64("deposit-root", 0), BlockHash: hashBytes("eth1", 0)},
		ETH1DataVotes:               []*phase0.ETH1Data{},
		Validators:                  validators,
		Balances:                    balances,
		RANDAOMixes:                 roots(65536),
		Slashings:                   make([]phase0.Gwei, 8192),
		PreviousEpochAttestations:   previous,
		CurrentEpochAttestations:    c.phase0PendingAttestations(epoch, slot),
		JustificationBits:           bitfield.NewBitvector4(),
		PreviousJustifiedCheckpoint: cp,
		CurrentJustifiedCheckpoint:  cp,
		FinalizedCheckpoint:         cp,
	}
}
