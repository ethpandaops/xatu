package main

import (
	"crypto/sha256"
	"encoding/binary"
	"math/rand/v2"
	"runtime"
	"sync"
	"sync/atomic"
	"time"

	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	lru "github.com/hashicorp/golang-lru/v2"
	zcommon "github.com/protolambda/zrnt/eth2/beacon/common"
)

const (
	slotsPerEpoch        = 32
	epochsPerSyncPeriod  = 256
	syncCommitteeSize    = 512
	maxCommitteesPerSlot = 64
	targetCommitteeSize  = 128
	farFutureEpoch       = uint64(18446744073709551615)
)

type forkName string

const (
	forkPhase0  forkName = "phase0"
	forkDeneb   forkName = "deneb"
	forkElectra forkName = "electra"
	forkFulu    forkName = "fulu"
	forkGloas   forkName = "gloas"
)

type forkEpochs struct {
	altair, electra, fulu, gloas uint64
}

type chain struct {
	genesisTime    time.Time
	secondsPerSlot uint64
	validators     uint64
	altairEpoch    uint64
	electraEpoch   uint64
	fuluEpoch      uint64
	gloasEpoch     uint64
	chainID        uint64
	anchorSlot     uint64
	finalized      atomic.Int64

	mu         sync.RWMutex
	roots      []phase0.Root
	bodyRoots  []phase0.Root
	rootToSlot map[phase0.Root]uint64

	shuffles    *lru.Cache[uint64, []uint32]
	phase0Comms *lru.Cache[uint64, [][][]zcommon.ValidatorIndex]
	pools       *pools

	duplicateBlobs bool
}

func newChain(genesis time.Time, secondsPerSlot, validators, chainID, anchorSlot uint64, f forkEpochs, p *pools) *chain {
	shuffles, _ := lru.New[uint64, []uint32](16)
	phase0Comms, _ := lru.New[uint64, [][][]zcommon.ValidatorIndex](16)

	return &chain{
		genesisTime:    genesis,
		secondsPerSlot: secondsPerSlot,
		validators:     validators,
		altairEpoch:    f.altair,
		electraEpoch:   f.electra,
		fuluEpoch:      f.fulu,
		gloasEpoch:     f.gloas,
		chainID:        chainID,
		anchorSlot:     anchorSlot,
		rootToSlot:     map[phase0.Root]uint64{},
		shuffles:       shuffles,
		phase0Comms:    phase0Comms,
		pools:          p,
	}
}

func (c *chain) currentSlot() uint64 {
	elapsed := time.Since(c.genesisTime)
	if elapsed < 0 {
		return 0
	}

	return uint64(elapsed / (time.Duration(c.secondsPerSlot) * time.Second))
}

func (c *chain) currentEpoch() uint64 {
	return c.currentSlot() / slotsPerEpoch
}

func (c *chain) finalizedEpoch() uint64 {
	if f := c.finalized.Load(); f >= 0 {
		return uint64(f)
	}

	cur := c.currentEpoch()
	if cur < 2 {
		return 0
	}

	return cur - 2
}

func (c *chain) fork(slot uint64) forkName {
	epoch := slot / slotsPerEpoch

	switch {
	case epoch < c.altairEpoch:
		return forkPhase0
	case epoch >= c.gloasEpoch:
		return forkGloas
	case epoch >= c.fuluEpoch:
		return forkFulu
	case epoch >= c.electraEpoch:
		return forkElectra
	default:
		return forkDeneb
	}
}

func (c *chain) missed(slot uint64) bool {
	return slot > c.anchorSlot && slot%113 == 57
}

func (c *chain) committeesPerSlot() uint64 {
	n := c.validators / slotsPerEpoch / targetCommitteeSize

	return max(1, min(maxCommitteesPerSlot, n))
}

func hashU64(tag string, vals ...uint64) [32]byte {
	h := sha256.New()
	h.Write([]byte(tag))

	var buf [8]byte

	for _, v := range vals {
		binary.LittleEndian.PutUint64(buf[:], v)
		h.Write(buf[:])
	}

	var out [32]byte

	copy(out[:], h.Sum(nil))

	return out
}

func mix(vals ...uint64) uint64 {
	h := uint64(0x9e3779b97f4a7c15)

	for _, v := range vals {
		h ^= v + 0x9e3779b97f4a7c15 + (h << 6) + (h >> 2)
		h = (h ^ (h >> 30)) * 0xbf58476d1ce4e5b9
		h = (h ^ (h >> 27)) * 0x94d049bb133111eb
		h ^= h >> 31
	}

	return h
}

func (c *chain) proposer(slot uint64) uint64 {
	return mix(1, slot) % c.validators
}

func (c *chain) shuffle(seed uint64) []uint32 {
	if v, ok := c.shuffles.Get(seed); ok {
		return v
	}

	perm := make([]uint32, c.validators)
	for i := range perm {
		perm[i] = uint32(i)
	}

	r := rand.New(rand.NewPCG(seed, 0x9e3779b97f4a7c15))
	r.Shuffle(len(perm), func(i, j int) { perm[i], perm[j] = perm[j], perm[i] })

	c.shuffles.Add(seed, perm)

	return perm
}

func (c *chain) committee(slot, index uint64) []uint32 {
	epoch := slot / slotsPerEpoch
	perm := c.shuffle(epoch)
	cps := c.committeesPerSlot()
	n := slotsPerEpoch * cps
	j := (slot%slotsPerEpoch)*cps + index
	start := c.validators * j / n
	end := c.validators * (j + 1) / n

	return perm[start:end]
}

func (c *chain) syncCommittee(epoch uint64) []uint32 {
	period := epoch / epochsPerSyncPeriod
	perm := c.shuffle(1_000_000_000 + period)

	out := make([]uint32, syncCommitteeSize)
	for i := range out {
		out[i] = perm[i%len(perm)]
	}

	return out
}

func (c *chain) stateRoot(slot uint64) phase0.Root {
	return hashU64("state", slot)
}

func (c *chain) ensure(slot uint64) {
	c.mu.RLock()
	have := uint64(len(c.roots))
	c.mu.RUnlock()

	if c.anchorSlot+have > slot {
		return
	}

	c.mu.Lock()
	defer c.mu.Unlock()

	from := c.anchorSlot + uint64(len(c.roots))
	if from > slot {
		return
	}

	count := slot - from + 1
	bodyRoots := make([]phase0.Root, count)

	var wg sync.WaitGroup

	workers := runtime.NumCPU()
	next := atomic.Uint64{}

	for range workers {
		wg.Add(1)

		go func() {
			defer wg.Done()

			for {
				i := next.Add(1) - 1
				if i >= count {
					return
				}

				s := from + i
				if c.missed(s) {
					continue
				}

				root, err := c.buildBody(s).hashTreeRoot()
				if err != nil {
					panic(err)
				}

				bodyRoots[i] = root
			}
		}()
	}

	wg.Wait()

	parent := hashU64("anchor-parent", c.anchorSlot)

	for k := len(c.roots) - 1; k >= 0; k-- {
		if !c.missed(c.anchorSlot + uint64(k)) {
			parent = c.roots[k]

			break
		}
	}

	for i := range count {
		s := from + i

		if c.missed(s) {
			c.roots = append(c.roots, phase0.Root{})
			c.bodyRoots = append(c.bodyRoots, phase0.Root{})

			continue
		}

		header := &phase0.BeaconBlockHeader{
			Slot:          phase0.Slot(s),
			ProposerIndex: phase0.ValidatorIndex(c.proposer(s)),
			ParentRoot:    parent,
			StateRoot:     c.stateRoot(s),
			BodyRoot:      bodyRoots[i],
		}

		root, err := header.HashTreeRoot()
		if err != nil {
			panic(err)
		}

		c.roots = append(c.roots, root)
		c.bodyRoots = append(c.bodyRoots, bodyRoots[i])
		c.rootToSlot[root] = s
		parent = root
	}
}

func (c *chain) header(slot uint64) (*phase0.BeaconBlockHeader, phase0.Root, bool) {
	if slot < c.anchorSlot || slot > c.currentSlot() || c.missed(slot) {
		return nil, phase0.Root{}, false
	}

	c.ensure(slot)

	c.mu.RLock()
	defer c.mu.RUnlock()

	i := slot - c.anchorSlot
	parent := hashU64("anchor-parent", c.anchorSlot)

	for k := int(i) - 1; k >= 0; k-- {
		if !c.missed(c.anchorSlot + uint64(k)) {
			parent = c.roots[k]

			break
		}
	}

	return &phase0.BeaconBlockHeader{
		Slot:          phase0.Slot(slot),
		ProposerIndex: phase0.ValidatorIndex(c.proposer(slot)),
		ParentRoot:    parent,
		StateRoot:     c.stateRoot(slot),
		BodyRoot:      c.bodyRoots[i],
	}, c.roots[i], true
}

func (c *chain) slotForRoot(root phase0.Root) (uint64, bool) {
	c.mu.RLock()
	defer c.mu.RUnlock()

	s, ok := c.rootToSlot[root]

	return s, ok
}

func (c *chain) blockRootAtOrBefore(slot uint64) phase0.Root {
	for s := slot; s >= c.anchorSlot; s-- {
		if _, root, ok := c.header(s); ok {
			return root
		}

		if s == 0 {
			break
		}
	}

	return hashU64("anchor-parent", c.anchorSlot)
}

func hashBytes(tag string, vals ...uint64) []byte {
	h := hashU64(tag, vals...)

	return h[:]
}
