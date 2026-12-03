package main

import (
	"crypto/ecdsa"
	"crypto/sha256"
	"fmt"
	"math/big"
	"math/rand/v2"

	bitfield "github.com/OffchainLabs/go-bitfield"
	"github.com/ethereum/go-ethereum/common"
	"github.com/ethereum/go-ethereum/core/types"
	"github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/crypto/kzg4844"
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

const blobSize = 131072

type blobEntry struct {
	blob       deneb.Blob
	commitment deneb.KZGCommitment
	proof      deneb.KZGProof
	tx         []byte
}

type pools struct {
	sigs      []phase0.BLSSignature
	addresses []bellatrix.ExecutionAddress
	txs       [][]byte
	setCode   [][]byte
	blobs     []*blobEntry
}

func newPools(chainID uint64) *pools {
	r := rand.New(rand.NewPCG(42, 4242))
	p := &pools{}

	for i := range 64 {
		seed := sha256.Sum256([]byte(fmt.Sprintf("bls-%d", i)))
		sk := blst.KeyGen(seed[:])
		sig := new(blst.P2Affine).Sign(sk, seed[:], []byte("BLS_SIG_BLS12381G2_XMD:SHA-256_SSWU_RO_POP_"))

		var s phase0.BLSSignature
		copy(s[:], sig.Compress())
		p.sigs = append(p.sigs, s)
	}

	for range 256 {
		var a bellatrix.ExecutionAddress
		fill(r, a[:])
		p.addresses = append(p.addresses, a)
	}

	keys := make([]*ecdsa.PrivateKey, 128)
	for i := range keys {
		seed := sha256.Sum256([]byte(fmt.Sprintf("key-%d", i)))

		k, err := crypto.ToECDSA(seed[:])
		if err != nil {
			panic(err)
		}

		keys[i] = k
	}

	signer := types.LatestSignerForChainID(new(big.Int).SetUint64(chainID))
	cid := uint256.NewInt(chainID)
	gwei := uint64(1_000_000_000)

	randData := func() []byte {
		var n int

		switch r.IntN(4) {
		case 0:
			n = 0
		case 1:
			n = 68
		case 2:
			n = 100 + r.IntN(300)
		default:
			n = 400 + r.IntN(900)
		}

		d := make([]byte, n)
		fill(r, d)

		return d
	}

	to := func() common.Address { return common.Address(p.addresses[r.IntN(len(p.addresses))]) }

	for i := range 3000 {
		key := keys[i%len(keys)]
		nonce := uint64(r.IntN(100000))
		tip := uint256.NewInt(uint64(r.IntN(2000)) * gwei / 1000)
		feeCap := uint256.NewInt((8 + uint64(r.IntN(60))) * gwei)
		value := uint256.NewInt(uint64(r.IntN(1_000_000)) * 1_000_000_000_000)

		var inner types.TxData

		switch i % 20 {
		case 0, 1:
			inner = &types.LegacyTx{Nonce: nonce, GasPrice: big.NewInt(int64(10+r.IntN(30)) * int64(gwei)), Gas: 21000 + uint64(r.IntN(200000)), To: ptr(to()), Value: value.ToBig(), Data: randData()}
		case 2:
			inner = &types.AccessListTx{ChainID: cid.ToBig(), Nonce: nonce, GasPrice: big.NewInt(int64(10+r.IntN(30)) * int64(gwei)), Gas: 50000 + uint64(r.IntN(200000)), To: ptr(to()), Value: value.ToBig(), Data: randData(), AccessList: types.AccessList{{Address: to(), StorageKeys: []common.Hash{common.Hash(hashU64("slot", uint64(i)))}}}}
		case 3:
			inner = &types.DynamicFeeTx{ChainID: cid.ToBig(), Nonce: nonce, GasTipCap: tip.ToBig(), GasFeeCap: feeCap.ToBig(), Gas: 1_000_000, To: nil, Value: big.NewInt(0), Data: randData()}
		default:
			inner = &types.DynamicFeeTx{ChainID: cid.ToBig(), Nonce: nonce, GasTipCap: tip.ToBig(), GasFeeCap: feeCap.ToBig(), Gas: 21000 + uint64(r.IntN(300000)), To: ptr(to()), Value: value.ToBig(), Data: randData()}
		}

		p.txs = append(p.txs, signRaw(types.NewTx(inner), signer, key))
	}

	for i := range 64 {
		key := keys[i%len(keys)]

		var auths []types.SetCodeAuthorization

		for j := range 1 + i%3 {
			auth, err := types.SignSetCode(keys[(i+j+7)%len(keys)], types.SetCodeAuthorization{ChainID: *cid, Address: to(), Nonce: uint64(r.IntN(1000))})
			if err != nil {
				panic(err)
			}

			auths = append(auths, auth)
		}

		inner := &types.SetCodeTx{ChainID: cid, Nonce: uint64(r.IntN(1000)), GasTipCap: uint256.NewInt(gwei), GasFeeCap: uint256.NewInt(30 * gwei), Gas: 100000, To: to(), Value: uint256.NewInt(0), Data: randData(), AuthList: auths}
		p.setCode = append(p.setCode, signRaw(types.NewTx(inner), signer, key))
	}

	for i := range 48 {
		e := &blobEntry{}
		used := blobSize * (1 + i%4) / 4

		for off := 0; off < used; off += 32 {
			fill(r, e.blob[off+1:off+32])
		}

		commitment, err := kzg4844.BlobToCommitment((*kzg4844.Blob)(&e.blob))
		if err != nil {
			panic(err)
		}

		e.commitment = deneb.KZGCommitment(commitment)
		fill(r, e.proof[:])

		vh := sha256.Sum256(e.commitment[:])
		vh[0] = 0x01

		inner := &types.BlobTx{ChainID: cid, Nonce: uint64(r.IntN(1000)), GasTipCap: uint256.NewInt(gwei), GasFeeCap: uint256.NewInt(40 * gwei), Gas: 21000, To: to(), Value: uint256.NewInt(0), Data: nil, BlobFeeCap: uint256.NewInt(10 * gwei), BlobHashes: []common.Hash{vh}}
		e.tx = signRaw(types.NewTx(inner), signer, keys[i%len(keys)])
		p.blobs = append(p.blobs, e)
	}

	return p
}

func ptr[T any](v T) *T { return &v }

func fill(r *rand.Rand, b []byte) {
	for i := range b {
		b[i] = byte(r.Uint32())
	}
}

func signRaw(tx *types.Transaction, signer types.Signer, key *ecdsa.PrivateKey) []byte {
	signed, err := types.SignTx(tx, signer, key)
	if err != nil {
		panic(err)
	}

	raw, err := signed.MarshalBinary()
	if err != nil {
		panic(err)
	}

	return raw
}

type body struct {
	fork     forkName
	phase0   *phase0.BeaconBlockBody
	deneb    *deneb.BeaconBlockBody
	electra  *electra.BeaconBlockBody
	gloas    *gloas.BeaconBlockBody
	envelope *gloas.ExecutionPayloadEnvelope
}

func (b *body) hashTreeRoot() (phase0.Root, error) {
	switch {
	case b.phase0 != nil:
		return b.phase0.HashTreeRoot()
	case b.deneb != nil:
		return b.deneb.HashTreeRoot()
	case b.gloas != nil:
		return b.gloas.HashTreeRoot()
	}

	return b.electra.HashTreeRoot()
}

func (c *chain) blobs(slot uint64) []*blobEntry {
	p := c.pools
	n := c.blobCount(slot)
	start := int(mix(5, slot) % uint64(len(p.blobs)))
	entries := make([]*blobEntry, n)

	for i := range n {
		entries[i] = p.blobs[(start+i)%len(p.blobs)]
	}

	if c.duplicateBlobs && c.fork(slot) == forkGloas && n >= 2 && mix(11, slot)%3 == 0 {
		entries[n-1] = entries[0]
	}

	return entries
}

// Teku's /eth/v1/beacon/blobs returns a blob committed to twice once.
func uniqueBlobs(entries []*blobEntry) []*blobEntry {
	seen := make(map[*blobEntry]bool, len(entries))
	unique := make([]*blobEntry, 0, len(entries))

	for _, e := range entries {
		if !seen[e] {
			seen[e] = true
			unique = append(unique, e)
		}
	}

	return unique
}

func (c *chain) blobCount(slot uint64) int {
	maxBlobs := uint64(6)
	if c.fork(slot) != forkDeneb {
		maxBlobs = 9
	}

	return int(mix(7, slot) % (maxBlobs + 1))
}

func (c *chain) attestationData(attSlot, index uint64) *phase0.AttestationData {
	epoch := attSlot / slotsPerEpoch

	return &phase0.AttestationData{
		Slot:            phase0.Slot(attSlot),
		Index:           phase0.CommitteeIndex(index),
		BeaconBlockRoot: hashU64("vote", attSlot),
		Source:          &phase0.Checkpoint{Epoch: phase0.Epoch(max(epoch, 1) - 1), Root: hashU64("cp", max(epoch, 1)-1)},
		Target:          &phase0.Checkpoint{Epoch: phase0.Epoch(epoch), Root: hashU64("cp", epoch)},
	}
}

func (c *chain) committeeSize(slot, index uint64) uint64 {
	cps := c.committeesPerSlot()
	n := slotsPerEpoch * cps
	j := (slot%slotsPerEpoch)*cps + index

	return c.validators*(j+1)/n - c.validators*j/n
}

func (c *chain) bits(n uint64, seed ...uint64) bitfield.Bitlist {
	b := bitfield.NewBitlist(n)
	base := mix(seed...)

	for i := range n {
		if mix(base, i)%10 != 0 {
			b.SetBitAt(i, true)
		}
	}

	return b
}

func (c *chain) pubkey(index uint64) phase0.BLSPubKey {
	var k phase0.BLSPubKey

	a := hashU64("pk", index)
	b := hashU64("pk2", index)
	copy(k[:32], a[:])
	copy(k[32:], b[:16])

	return k
}

func (c *chain) buildBody(slot uint64) *body {
	p := c.pools
	fork := c.fork(slot)
	epoch := slot / slotsPerEpoch
	cps := c.committeesPerSlot()

	var graffiti [32]byte

	copy(graffiti[:], fmt.Sprintf("xatu-mock/%d", slot%7))

	randao := p.sigs[slot%uint64(len(p.sigs))]
	eth1 := &phase0.ETH1Data{DepositRoot: hashU64("deposit-root", epoch/64), DepositCount: 1_000_000 + epoch/64, BlockHash: hashBytes("eth1", epoch/64)}

	var syncBits bitfield.Bitvector512 = make([]byte, 64)
	for i := range uint64(syncCommitteeSize) {
		if mix(9, slot, i)%25 != 0 {
			syncBits.SetBitAt(i, true)
		}
	}

	sync := &altair.SyncAggregate{SyncCommitteeBits: syncBits, SyncCommitteeSignature: p.sigs[(slot+1)%uint64(len(p.sigs))]}

	blobs := c.blobs(slot)
	commitments := make([]deneb.KZGCommitment, 0, len(blobs))
	txs := make([]bellatrix.Transaction, 0, 220)
	nTx := 150 + int(mix(3, slot)%70)
	start := int(mix(4, slot) % uint64(len(p.txs)))

	for i := range nTx {
		txs = append(txs, p.txs[(start+i*7)%len(p.txs)])

		if fork != forkDeneb && i%40 == 13 {
			txs = append(txs, p.setCode[(start+i)%len(p.setCode)])
		}
	}

	for _, e := range blobs {
		commitments = append(commitments, e.commitment)
	}

	for _, e := range uniqueBlobs(blobs) {
		txs = append(txs, e.tx)
	}

	withdrawals := make([]*capella.Withdrawal, 16)
	for i := range withdrawals {
		idx := slot*16 + uint64(i)
		withdrawals[i] = &capella.Withdrawal{
			Index:          capella.WithdrawalIndex(idx),
			ValidatorIndex: phase0.ValidatorIndex(idx % c.validators),
			Address:        p.addresses[idx%uint64(len(p.addresses))],
			Amount:         phase0.Gwei(15_000_000 + mix(6, idx)%10_000_000),
		}
	}

	baseFee := uint256.NewInt(7_000_000_000 + (slot%1000)*1_000_000)
	payload := &deneb.ExecutionPayload{
		ParentHash:    hashU64("el", slot-1),
		FeeRecipient:  p.addresses[slot%uint64(len(p.addresses))],
		StateRoot:     hashU64("el-state", slot),
		ReceiptsRoot:  hashU64("el-receipts", slot),
		PrevRandao:    hashU64("prev-randao", slot),
		BlockNumber:   10_000_000 + slot,
		GasLimit:      36_000_000,
		GasUsed:       18_000_000 + mix(8, slot)%15_000_000,
		Timestamp:     uint64(c.genesisTime.Unix()) + slot*c.secondsPerSlot,
		ExtraData:     []byte("xatu-mock-builder"),
		BaseFeePerGas: baseFee,
		BlockHash:     hashU64("el", slot),
		Transactions:  txs,
		Withdrawals:   withdrawals,
		BlobGasUsed:   uint64(len(blobs)) * blobSize,
		ExcessBlobGas: 0,
	}
	copy(payload.LogsBloom[:], hashBytes("bloom", slot))

	var deposits []*phase0.Deposit
	if slot%50 == 3 {
		proof := make([][]byte, 33)
		for i := range proof {
			h := hashU64("proof", slot, uint64(i))
			proof[i] = h[:]
		}

		wc := hashU64("wc", slot)
		deposits = append(deposits, &phase0.Deposit{Proof: proof, Data: &phase0.DepositData{PublicKey: c.pubkey(c.validators + slot), WithdrawalCredentials: wc[:], Amount: 32_000_000_000, Signature: p.sigs[3]}})
	}

	var exits []*phase0.SignedVoluntaryExit
	for i := range slot % 20 / 18 * 2 {
		exits = append(exits, &phase0.SignedVoluntaryExit{Message: &phase0.VoluntaryExit{Epoch: phase0.Epoch(max(epoch, 1) - 1), ValidatorIndex: phase0.ValidatorIndex(mix(10, slot, i) % c.validators)}, Signature: p.sigs[(slot+i)%uint64(len(p.sigs))]})
	}

	var changes []*capella.SignedBLSToExecutionChange
	if slot%10 == 4 {
		for i := range 1 + slot%3 {
			changes = append(changes, &capella.SignedBLSToExecutionChange{Message: &capella.BLSToExecutionChange{ValidatorIndex: phase0.ValidatorIndex(mix(11, slot, i) % c.validators), FromBLSPubkey: c.pubkey(mix(12, slot, i) % c.validators), ToExecutionAddress: p.addresses[(slot+i)%uint64(len(p.addresses))]}, Signature: p.sigs[(slot+i+5)%uint64(len(p.sigs))]})
		}
	}

	var proposerSlashings []*phase0.ProposerSlashing
	if slot%200 == 17 && slot > 2 {
		h := func(n uint64) *phase0.SignedBeaconBlockHeader {
			return &phase0.SignedBeaconBlockHeader{Message: &phase0.BeaconBlockHeader{Slot: phase0.Slot(slot - 2), ProposerIndex: phase0.ValidatorIndex(c.proposer(slot - 2)), ParentRoot: hashU64("ps-parent", slot, n), StateRoot: hashU64("ps-state", slot, n), BodyRoot: hashU64("ps-body", slot, n)}, Signature: p.sigs[n]}
		}
		proposerSlashings = append(proposerSlashings, &phase0.ProposerSlashing{SignedHeader1: h(1), SignedHeader2: h(2)})
	}

	slashingIndices := func(n uint64) []uint64 {
		out := make([]uint64, 0, n)
		for i := range n {
			out = append(out, (mix(13, slot)%c.validators+i*31)%c.validators)
		}

		return out
	}

	if fork == forkPhase0 {
		var attesterSlashings []*phase0.AttesterSlashing
		if slot%300 == 29 && slot > 3 {
			data1 := c.attestationData(slot-3, 0)
			data2 := c.attestationData(slot-3, 0)
			data2.BeaconBlockRoot = hashU64("double", slot)
			attesterSlashings = append(attesterSlashings, &phase0.AttesterSlashing{
				Attestation1: &phase0.IndexedAttestation{AttestingIndices: slashingIndices(5), Data: data1, Signature: p.sigs[7]},
				Attestation2: &phase0.IndexedAttestation{AttestingIndices: slashingIndices(5), Data: data2, Signature: p.sigs[8]},
			})
		}

		return &body{fork: fork, phase0: c.phase0Body(slot, &phase0.BeaconBlockBody{
			RANDAOReveal: randao, ETH1Data: eth1, Graffiti: graffiti,
			ProposerSlashings: proposerSlashings, AttesterSlashings: attesterSlashings,
			Deposits: deposits, VoluntaryExits: exits,
		})}
	}

	if fork == forkDeneb {
		var atts []*phase0.Attestation

		for k := range uint64(128) {
			d := 1 + k/cps
			if slot < d {
				break
			}

			attSlot := slot - d
			index := k % cps
			atts = append(atts, &phase0.Attestation{AggregationBits: c.bits(c.committeeSize(attSlot, index), 14, slot, k), Data: c.attestationData(attSlot, index), Signature: p.sigs[(slot+k)%uint64(len(p.sigs))]})
		}

		var attesterSlashings []*phase0.AttesterSlashing
		if slot%300 == 29 && slot > 3 {
			data1 := c.attestationData(slot-3, 0)
			data2 := c.attestationData(slot-3, 0)
			data2.BeaconBlockRoot = hashU64("double", slot)
			attesterSlashings = append(attesterSlashings, &phase0.AttesterSlashing{
				Attestation1: &phase0.IndexedAttestation{AttestingIndices: slashingIndices(5), Data: data1, Signature: p.sigs[7]},
				Attestation2: &phase0.IndexedAttestation{AttestingIndices: slashingIndices(5), Data: data2, Signature: p.sigs[8]},
			})
		}

		return &body{fork: fork, deneb: &deneb.BeaconBlockBody{
			RANDAOReveal: randao, ETH1Data: eth1, Graffiti: graffiti,
			ProposerSlashings: proposerSlashings, AttesterSlashings: attesterSlashings, Attestations: atts,
			Deposits: deposits, VoluntaryExits: exits, SyncAggregate: sync, ExecutionPayload: payload,
			BLSToExecutionChanges: changes, BlobKZGCommitments: commitments,
		}}
	}

	var atts []*electra.Attestation

	for k := range uint64(8) {
		if slot < 1+k {
			break
		}

		attSlot := slot - 1 - k

		var total uint64
		for idx := range cps {
			total += c.committeeSize(attSlot, idx)
		}

		cb := bitfield.NewBitvector64()
		for idx := range cps {
			cb.SetBitAt(idx, true)
		}

		data := c.attestationData(attSlot, 0)
		atts = append(atts, &electra.Attestation{AggregationBits: c.bits(total, 15, slot, k), Data: data, Signature: p.sigs[(slot+k)%uint64(len(p.sigs))], CommitteeBits: cb})
	}

	var attesterSlashings []*electra.AttesterSlashing
	if slot%300 == 29 && slot > 3 {
		data1 := c.attestationData(slot-3, 0)
		data2 := c.attestationData(slot-3, 0)
		data2.BeaconBlockRoot = hashU64("double", slot)
		attesterSlashings = append(attesterSlashings, &electra.AttesterSlashing{
			Attestation1: &electra.IndexedAttestation{AttestingIndices: slashingIndices(5), Data: data1, Signature: p.sigs[7]},
			Attestation2: &electra.IndexedAttestation{AttestingIndices: slashingIndices(5), Data: data2, Signature: p.sigs[8]},
		})
	}

	requests := &electra.ExecutionRequests{}
	if slot%5 == 1 {
		for i := range 1 + slot%3 {
			wc := hashU64("req-wc", slot, i)
			requests.Deposits = append(requests.Deposits, &electra.DepositRequest{Pubkey: c.pubkey(c.validators + slot*4 + i), WithdrawalCredentials: wc[:], Amount: 32_000_000_000, Signature: p.sigs[(slot+i)%uint64(len(p.sigs))], Index: 2_000_000 + slot*4 + i})
		}
	}

	if slot%7 == 2 {
		requests.Withdrawals = append(requests.Withdrawals, &electra.WithdrawalRequest{SourceAddress: p.addresses[slot%uint64(len(p.addresses))], ValidatorPubkey: c.pubkey(mix(16, slot) % c.validators), Amount: phase0.Gwei(mix(17, slot) % 2_000_000_000)})
	}

	if slot%11 == 5 {
		requests.Consolidations = append(requests.Consolidations, &electra.ConsolidationRequest{SourceAddress: p.addresses[(slot+1)%uint64(len(p.addresses))], SourcePubkey: c.pubkey(mix(18, slot) % c.validators), TargetPubkey: c.pubkey(mix(19, slot) % c.validators)})
	}

	eb := &electra.BeaconBlockBody{
		RANDAOReveal: randao, ETH1Data: eth1, Graffiti: graffiti,
		ProposerSlashings: proposerSlashings, AttesterSlashings: attesterSlashings, Attestations: atts,
		Deposits: deposits, VoluntaryExits: exits, SyncAggregate: sync, ExecutionPayload: payload,
		BLSToExecutionChanges: changes, BlobKZGCommitments: commitments, ExecutionRequests: requests,
	}

	if fork == forkGloas {
		return c.gloasBody(slot, eb, payload)
	}

	return &body{fork: fork, electra: eb}
}
