package main

import (
	"bytes"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/ethpandaops/go-eth2-client/spec/deneb"
	"github.com/ethpandaops/go-eth2-client/spec/electra"
	"github.com/ethpandaops/go-eth2-client/spec/gloas"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
	lru "github.com/hashicorp/golang-lru/v2"
)

type server struct {
	c        *chain
	rendered *lru.Cache[string, []byte]
	blobs    *lru.Cache[string, []byte]
	misc     *lru.Cache[string, []byte]

	requests sync.Map

	missingEnvelope uint64
}

func newServer(c *chain) *server {
	rendered, _ := lru.New[string, []byte](768)
	blobs, _ := lru.New[string, []byte](48)
	misc, _ := lru.New[string, []byte](16)

	return &server{c: c, rendered: rendered, blobs: blobs, misc: misc}
}

func (s *server) count(name string) {
	v, _ := s.requests.LoadOrStore(name, new(atomic.Int64))
	v.(*atomic.Int64).Add(1)
}

func hexs(b []byte) string { return "0x" + hex.EncodeToString(b) }

func writeJSON(w http.ResponseWriter, version string, body []byte) {
	w.Header().Set("Content-Type", "application/json")

	if version != "" {
		w.Header().Set("Eth-Consensus-Version", version)
	}

	_, _ = w.Write(body)
}

func writeData(w http.ResponseWriter, version string, data any) {
	payload := map[string]any{"data": data, "execution_optimistic": false, "finalized": true}
	if version != "" {
		payload["version"] = version
	}

	b, err := json.Marshal(payload)
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)

		return
	}

	writeJSON(w, version, b)
}

func notFound(w http.ResponseWriter, msg string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusNotFound)
	_, _ = fmt.Fprintf(w, `{"code":404,"message":%q}`, msg)
}

func badRequest(w http.ResponseWriter, msg string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(http.StatusBadRequest)
	_, _ = fmt.Fprintf(w, `{"code":400,"message":%q}`, msg)
}

func (s *server) headSlot() uint64 {
	slot := s.c.currentSlot()
	for slot > s.c.anchorSlot && s.c.missed(slot) {
		slot--
	}

	return slot
}

func (s *server) resolveSlot(id string) (uint64, bool) {
	switch id {
	case "head":
		return s.headSlot(), true
	case "finalized":
		return s.c.finalizedEpoch() * slotsPerEpoch, true
	case "justified":
		return (s.c.finalizedEpoch() + 1) * slotsPerEpoch, true
	case "genesis":
		return s.c.anchorSlot, true
	}

	if strings.HasPrefix(id, "0x") {
		b, err := hex.DecodeString(id[2:])
		if err != nil || len(b) != 32 {
			return 0, false
		}

		return s.c.slotForRoot(phase0.Root(b))
	}

	v, err := strconv.ParseUint(id, 10, 64)
	if err != nil {
		return 0, false
	}

	return v, true
}

func (s *server) signedBlock(slot uint64) (any, string, bool) {
	header, _, ok := s.c.header(slot)
	if !ok {
		return nil, "", false
	}

	b := s.c.buildBody(slot)
	sig := s.c.pools.sigs[(slot+9)%uint64(len(s.c.pools.sigs))]

	switch {
	case b.phase0 != nil:
		return &phase0.SignedBeaconBlock{Message: &phase0.BeaconBlock{Slot: header.Slot, ProposerIndex: header.ProposerIndex, ParentRoot: header.ParentRoot, StateRoot: header.StateRoot, Body: b.phase0}, Signature: sig}, string(b.fork), true
	case b.gloas != nil:
		return &gloas.SignedBeaconBlock{Message: &gloas.BeaconBlock{Slot: header.Slot, ProposerIndex: header.ProposerIndex, ParentRoot: header.ParentRoot, StateRoot: header.StateRoot, Body: b.gloas}, Signature: sig}, string(b.fork), true
	}

	if b.deneb != nil {
		return &deneb.SignedBeaconBlock{Message: &deneb.BeaconBlock{Slot: header.Slot, ProposerIndex: header.ProposerIndex, ParentRoot: header.ParentRoot, StateRoot: header.StateRoot, Body: b.deneb}, Signature: sig}, string(b.fork), true
	}

	return &electra.SignedBeaconBlock{Message: &electra.BeaconBlock{Slot: header.Slot, ProposerIndex: header.ProposerIndex, ParentRoot: header.ParentRoot, StateRoot: header.StateRoot, Body: b.electra}, Signature: sig}, string(b.fork), true
}

func (s *server) handleBlock(w http.ResponseWriter, r *http.Request) {
	s.count("block")

	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "block not found")

		return
	}

	ssz := strings.Contains(r.Header.Get("Accept"), "application/octet-stream")
	key := fmt.Sprintf("block/%d/%v", slot, ssz)

	if cached, found := s.rendered.Get(key); found {
		version := string(s.c.fork(slot))
		if ssz {
			w.Header().Set("Content-Type", "application/octet-stream")
			w.Header().Set("Eth-Consensus-Version", version)
			_, _ = w.Write(cached)

			return
		}

		writeJSON(w, version, cached)

		return
	}

	block, version, ok := s.signedBlock(slot)
	if !ok {
		notFound(w, "block not found")

		return
	}

	if ssz {
		m, _ := block.(interface{ MarshalSSZ() ([]byte, error) })

		out, err := m.MarshalSSZ()
		if err != nil {
			http.Error(w, err.Error(), http.StatusInternalServerError)

			return
		}

		s.rendered.Add(key, out)
		w.Header().Set("Content-Type", "application/octet-stream")
		w.Header().Set("Eth-Consensus-Version", version)
		_, _ = w.Write(out)

		return
	}

	data, err := json.Marshal(block)
	if err != nil {
		http.Error(w, err.Error(), http.StatusInternalServerError)

		return
	}

	var buf bytes.Buffer

	buf.Grow(len(data) + 96)
	fmt.Fprintf(&buf, `{"version":%q,"execution_optimistic":false,"finalized":true,"data":`, version)
	buf.Write(data)
	buf.WriteByte('}')

	out := buf.Bytes()
	s.rendered.Add(key, out)
	writeJSON(w, version, out)
}

func headerJSON(h *phase0.BeaconBlockHeader, root phase0.Root, sig phase0.BLSSignature) map[string]any {
	return map[string]any{
		"root":      hexs(root[:]),
		"canonical": true,
		"header": map[string]any{
			"message": map[string]any{
				"slot":           strconv.FormatUint(uint64(h.Slot), 10),
				"proposer_index": strconv.FormatUint(uint64(h.ProposerIndex), 10),
				"parent_root":    hexs(h.ParentRoot[:]),
				"state_root":     hexs(h.StateRoot[:]),
				"body_root":      hexs(h.BodyRoot[:]),
			},
			"signature": hexs(sig[:]),
		},
	}
}

func (s *server) handleHeader(w http.ResponseWriter, r *http.Request) {
	s.count("header")

	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "header not found")

		return
	}

	h, root, ok := s.c.header(slot)
	if !ok {
		notFound(w, "header not found")

		return
	}

	writeData(w, "", headerJSON(h, root, s.c.pools.sigs[(slot+9)%uint64(len(s.c.pools.sigs))]))
}

func (s *server) handleBlockRoot(w http.ResponseWriter, r *http.Request) {
	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "block not found")

		return
	}

	_, root, ok := s.c.header(slot)
	if !ok {
		notFound(w, "block not found")

		return
	}

	writeData(w, "", map[string]any{"root": hexs(root[:])})
}

func (s *server) handleBlobSidecars(w http.ResponseWriter, r *http.Request) {
	s.count("blob_sidecars")

	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "block not found")

		return
	}

	ssz := strings.Contains(r.Header.Get("Accept"), "application/octet-stream")
	key := fmt.Sprintf("blobs/%d/%v", slot, ssz)

	if cached, found := s.blobs.Get(key); found {
		writeBlobSidecars(w, string(s.c.fork(slot)), cached, ssz)

		return
	}

	h, root, ok := s.c.header(slot)
	if !ok {
		notFound(w, "block not found")

		return
	}

	p := s.c.pools
	n := s.c.blobCount(slot)
	start := int(mix(5, slot) % uint64(len(p.blobs)))
	sig := p.sigs[(slot+9)%uint64(len(p.sigs))]

	if ssz {
		out := make([]byte, 0, n*(blobSize+1024))

		for i := range n {
			e := p.blobs[(start+i)%len(p.blobs)]
			proof := make(deneb.KZGCommitmentInclusionProof, 17)

			for j := range proof {
				proof[j] = deneb.KZGCommitmentInclusionProofElement(hashU64("inclusion", slot, uint64(i), uint64(j)))
			}

			sidecar := &deneb.BlobSidecar{
				Index:                       deneb.BlobIndex(i),
				Blob:                        e.blob,
				KZGCommitment:               e.commitment,
				KZGProof:                    e.proof,
				SignedBlockHeader:           &phase0.SignedBeaconBlockHeader{Message: h, Signature: sig},
				KZGCommitmentInclusionProof: proof,
			}

			encoded, err := sidecar.MarshalSSZ()
			if err != nil {
				http.Error(w, err.Error(), http.StatusInternalServerError)

				return
			}

			out = append(out, encoded...)
		}

		s.blobs.Add(key, out)
		writeBlobSidecars(w, string(s.c.fork(slot)), out, true)

		return
	}

	hdr := headerJSON(h, root, sig)["header"]

	var buf bytes.Buffer

	buf.Grow(n*(2*blobSize+1024) + 64)
	buf.WriteString(`{"data":[`)

	for i := range n {
		e := p.blobs[(start+i)%len(p.blobs)]
		if i > 0 {
			buf.WriteByte(',')
		}

		proof := make([]string, 17)
		for j := range proof {
			x := hashU64("inclusion", slot, uint64(i), uint64(j))
			proof[j] = hexs(x[:])
		}

		hb, _ := json.Marshal(hdr)
		pb, _ := json.Marshal(proof)
		fmt.Fprintf(&buf, `{"index":"%d","blob":"0x`, i)
		buf.WriteString(hex.EncodeToString(e.blob[:]))
		fmt.Fprintf(&buf, `","kzg_commitment":%q,"kzg_proof":%q,"signed_block_header":%s,"kzg_commitment_inclusion_proof":%s}`, hexs(e.commitment[:]), hexs(e.proof[:]), hb, pb)
	}

	fmt.Fprintf(&buf, `],"version":%q,"execution_optimistic":false,"finalized":true}`, s.c.fork(slot))

	out := buf.Bytes()
	s.blobs.Add(key, out)
	writeJSON(w, string(s.c.fork(slot)), out)
}

func writeBlobSidecars(w http.ResponseWriter, version string, body []byte, ssz bool) {
	if !ssz {
		writeJSON(w, version, body)

		return
	}

	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Eth-Consensus-Version", version)
	_, _ = w.Write(body)
}

func u(v uint64) string { return strconv.FormatUint(v, 10) }

func (s *server) handleProposerDuties(w http.ResponseWriter, r *http.Request) {
	s.count("proposer_duties")

	epoch, err := strconv.ParseUint(r.PathValue("epoch"), 10, 64)
	if err != nil {
		badRequest(w, "bad epoch")

		return
	}

	duties := make([]map[string]string, 0, slotsPerEpoch)

	for i := range uint64(slotsPerEpoch) {
		slot := epoch*slotsPerEpoch + i
		idx := s.c.proposer(slot)
		pk := s.c.pubkey(idx)
		duties = append(duties, map[string]string{"pubkey": hexs(pk[:]), "validator_index": u(idx), "slot": u(slot)})
	}

	out, _ := json.Marshal(map[string]any{"data": duties, "dependent_root": hexs(hashBytes("dep", epoch)), "execution_optimistic": false})
	writeJSON(w, "", out)
}

func (s *server) stateEpoch(r *http.Request) (uint64, bool) {
	slot, ok := s.resolveSlot(r.PathValue("state"))
	if !ok {
		return 0, false
	}

	return slot / slotsPerEpoch, true
}

func (s *server) handleCommittees(w http.ResponseWriter, r *http.Request) {
	s.count("committees")

	epoch, ok := s.stateEpoch(r)
	if !ok {
		notFound(w, "state not found")

		return
	}

	if e := r.URL.Query().Get("epoch"); e != "" {
		v, err := strconv.ParseUint(e, 10, 64)
		if err != nil {
			badRequest(w, "bad epoch")

			return
		}

		epoch = v
	}

	key := fmt.Sprintf("committees/%d", epoch)
	if cached, found := s.misc.Get(key); found {
		writeJSON(w, "", cached)

		return
	}

	var buf bytes.Buffer

	buf.WriteString(`{"execution_optimistic":false,"finalized":true,"data":[`)

	first := true
	cps := s.c.committeesPerSlot()

	for i := range uint64(slotsPerEpoch) {
		slot := epoch*slotsPerEpoch + i
		for idx := range cps {
			if !first {
				buf.WriteByte(',')
			}

			first = false

			fmt.Fprintf(&buf, `{"index":"%d","slot":"%d","validators":[`, idx, slot)

			for j, v := range s.c.committee(slot, idx) {
				if j > 0 {
					buf.WriteByte(',')
				}

				buf.WriteByte('"')
				buf.WriteString(strconv.FormatUint(uint64(v), 10))
				buf.WriteByte('"')
			}

			buf.WriteString("]}")
		}
	}

	buf.WriteString("]}")

	out := buf.Bytes()
	s.misc.Add(key, out)
	writeJSON(w, "", out)
}

func (s *server) handleSyncCommittees(w http.ResponseWriter, r *http.Request) {
	s.count("sync_committees")

	epoch, ok := s.stateEpoch(r)
	if !ok {
		notFound(w, "state not found")

		return
	}

	if e := r.URL.Query().Get("epoch"); e != "" {
		v, err := strconv.ParseUint(e, 10, 64)
		if err != nil {
			badRequest(w, "bad epoch")

			return
		}

		epoch = v
	}

	members := s.c.syncCommittee(epoch)
	validators := make([]string, len(members))

	for i, v := range members {
		validators[i] = u(uint64(v))
	}

	aggregates := make([][]string, 4)
	for i := range aggregates {
		aggregates[i] = validators[i*128 : (i+1)*128]
	}

	writeData(w, "", map[string]any{"validators": validators, "validator_aggregates": aggregates})
}

func (s *server) handleValidators(w http.ResponseWriter, r *http.Request) {
	s.count("validators")

	epoch, ok := s.stateEpoch(r)
	if !ok {
		notFound(w, "state not found")

		return
	}

	key := fmt.Sprintf("validators/%d", epoch)
	if cached, found := s.misc.Get(key); found {
		writeJSON(w, "", cached)

		return
	}

	var buf bytes.Buffer

	buf.Grow(int(s.c.validators) * 400)
	buf.WriteString(`{"execution_optimistic":false,"finalized":true,"data":[`)

	for i := range s.c.validators {
		if i > 0 {
			buf.WriteByte(',')
		}

		v, balance := s.c.validator(i)
		fmt.Fprintf(&buf, `{"index":"%d","balance":"%d","status":%q,"validator":{"pubkey":%q,"withdrawal_credentials":%q,"effective_balance":"%d","slashed":%t,"activation_eligibility_epoch":"%d","activation_epoch":"%d","exit_epoch":"%d","withdrawable_epoch":"%d"}}`,
			i, balance, validatorStatus(v, balance, epoch), hexs(v.PublicKey[:]), hexs(v.WithdrawalCredentials), v.EffectiveBalance, v.Slashed,
			v.ActivationEligibilityEpoch, v.ActivationEpoch, v.ExitEpoch, v.WithdrawableEpoch)
	}

	buf.WriteString("]}")

	out := buf.Bytes()
	s.misc.Add(key, out)
	writeJSON(w, "", out)
}

func (s *server) checkpoint(epoch uint64) map[string]string {
	root := s.c.blockRootAtOrBefore(epoch * slotsPerEpoch)

	return map[string]string{"epoch": u(epoch), "root": hexs(root[:])}
}

func (s *server) handleFinality(w http.ResponseWriter, r *http.Request) {
	s.count("finality")

	id := r.PathValue("state")

	var finalized uint64

	if id == "head" || id == "finalized" || id == "justified" {
		finalized = s.c.finalizedEpoch()
	} else {
		epoch, ok := s.stateEpoch(r)
		if !ok {
			notFound(w, "state not found")

			return
		}

		finalized = max(epoch, 2) - 2
	}

	writeData(w, "", map[string]any{
		"previous_justified": s.checkpoint(finalized),
		"current_justified":  s.checkpoint(finalized + 1),
		"finalized":          s.checkpoint(finalized),
	})
}

func (s *server) handleRandao(w http.ResponseWriter, r *http.Request) {
	s.count("randao")

	epoch, ok := s.stateEpoch(r)
	if !ok {
		notFound(w, "state not found")

		return
	}

	writeData(w, "", map[string]string{"randao": hexs(hashBytes("randao", epoch))})
}

func (s *server) handleBlockRewards(w http.ResponseWriter, r *http.Request) {
	s.count("block_rewards")

	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "block not found")

		return
	}

	if _, _, ok := s.c.header(slot); !ok {
		notFound(w, "block not found")

		return
	}

	att := 30_000_000 + mix(21, slot)%10_000_000
	sync := 1_000_000 + mix(22, slot)%500_000

	var ps, as uint64
	if slot%200 == 17 {
		ps = 15_000_000
	}

	if slot%300 == 29 {
		as = 20_000_000
	}

	writeData(w, "", map[string]string{
		"proposer_index": u(s.c.proposer(slot)), "total": u(att + sync + ps + as), "attestations": u(att),
		"sync_aggregate": u(sync), "proposer_slashings": u(ps), "attester_slashings": u(as),
	})
}

func (s *server) handleAttestationRewards(w http.ResponseWriter, r *http.Request) {
	s.count("attestation_rewards")

	epoch, err := strconv.ParseUint(r.PathValue("epoch"), 10, 64)
	if err != nil {
		badRequest(w, "bad epoch")

		return
	}

	key := fmt.Sprintf("attrewards/%d", epoch)
	if cached, found := s.misc.Get(key); found {
		writeJSON(w, "", cached)

		return
	}

	var buf bytes.Buffer

	buf.WriteString(`{"execution_optimistic":false,"finalized":true,"data":{"ideal_rewards":[{"effective_balance":"32000000000","head":"2800","target":"5300","source":"2800","inclusion_delay":"0","inactivity":"0"}],"total_rewards":[`)

	for i := range s.c.validators {
		if i > 0 {
			buf.WriteByte(',')
		}

		m := mix(23, epoch, i)
		if m%50 == 0 {
			fmt.Fprintf(&buf, `{"validator_index":"%d","head":"0","target":"-5300","source":"-2800","inactivity":"0"}`, i)

			continue
		}

		fmt.Fprintf(&buf, `{"validator_index":"%d","head":"%d","target":"%d","source":"%d","inactivity":"0"}`, i, 2700+m%100, 5200+m%100, 2700+m%100)
	}

	buf.WriteString("]}}")

	out := buf.Bytes()
	s.misc.Add(key, out)
	writeJSON(w, "", out)
}

func (s *server) handleSyncCommitteeRewards(w http.ResponseWriter, r *http.Request) {
	s.count("sync_committee_rewards")

	slot, ok := s.resolveSlot(r.PathValue("id"))
	if !ok {
		notFound(w, "block not found")

		return
	}

	if _, _, ok := s.c.header(slot); !ok {
		notFound(w, "block not found")

		return
	}

	members := s.c.syncCommittee(slot / slotsPerEpoch)
	out := make([]map[string]string, 0, len(members))

	for i, v := range members {
		reward := int64(21000)
		if mix(9, slot, uint64(i))%25 == 0 {
			reward = -21000
		}

		out = append(out, map[string]string{"validator_index": u(uint64(v)), "reward": strconv.FormatInt(reward, 10)})
	}

	writeData(w, "", out)
}

func (s *server) electraState(w http.ResponseWriter, r *http.Request) (uint64, bool) {
	epoch, ok := s.stateEpoch(r)
	if !ok {
		notFound(w, "state not found")

		return 0, false
	}

	if epoch < s.c.electraEpoch {
		badRequest(w, "state is pre-electra")

		return 0, false
	}

	return epoch, true
}

func (s *server) handlePendingDeposits(w http.ResponseWriter, r *http.Request) {
	s.count("pending_deposits")

	epoch, ok := s.electraState(w, r)
	if !ok {
		return
	}

	out := make([]map[string]string, 0, 40)

	for i := range uint64(40) {
		pk := s.c.pubkey(s.c.validators + epoch*40 + i)
		wc := hashU64("pd-wc", epoch, i)
		sig := s.c.pools.sigs[(epoch+i)%uint64(len(s.c.pools.sigs))]
		out = append(out, map[string]string{"pubkey": hexs(pk[:]), "withdrawal_credentials": hexs(wc[:]), "amount": "32000000000", "signature": hexs(sig[:]), "slot": u(epoch*slotsPerEpoch - min(epoch*slotsPerEpoch, i*3))})
	}

	writeData(w, string(s.c.fork(epoch*slotsPerEpoch)), out)
}

func (s *server) handlePendingPartialWithdrawals(w http.ResponseWriter, r *http.Request) {
	s.count("pending_partial_withdrawals")

	epoch, ok := s.electraState(w, r)
	if !ok {
		return
	}

	out := make([]map[string]string, 0, 12)
	for i := range uint64(12) {
		out = append(out, map[string]string{"validator_index": u(mix(24, epoch, i) % s.c.validators), "amount": u(1_000_000_000 + i), "withdrawable_epoch": u(epoch + 256 + i)})
	}

	writeData(w, string(s.c.fork(epoch*slotsPerEpoch)), out)
}

func (s *server) handlePendingConsolidations(w http.ResponseWriter, r *http.Request) {
	s.count("pending_consolidations")

	epoch, ok := s.electraState(w, r)
	if !ok {
		return
	}

	out := make([]map[string]string, 0, 5)
	for i := range uint64(5) {
		out = append(out, map[string]string{"source_index": u(mix(25, epoch, i) % s.c.validators), "target_index": u(mix(26, epoch, i) % s.c.validators)})
	}

	writeData(w, string(s.c.fork(epoch*slotsPerEpoch)), out)
}
