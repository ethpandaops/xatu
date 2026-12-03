package main

import (
	"context"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"math/rand/v2"
	"net/http"
	"sort"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	bitfield "github.com/OffchainLabs/go-bitfield"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
)

type mock struct {
	genesis       time.Time
	slotDuration  time.Duration
	slotsPerEpoch uint64
	numRelays     int
	builders      []string
	validators    []string
	feeRecipients []string

	exitedValidators int

	bidsPerSlot   atomic.Int64
	loadBids      atomic.Int64
	registeredPct atomic.Int64
	failPct       atomic.Int64
	timeoutPct    atomic.Int64
	truncatePct   atomic.Int64
	malformedPct  atomic.Int64
	resetPct      atomic.Int64
	stallPct      atomic.Int64
	latencyMs     atomic.Int64
	faultRelays   atomic.Uint64
	relayUnique   atomic.Bool
	repeatBids    atomic.Bool
	sharedBids    atomic.Bool
	selfDup       atomic.Bool
	track         atomic.Bool

	reqSeq sync.Map

	counters sync.Map

	servedMu sync.Mutex
	served   map[servedKey]servedInfo
}

type servedInfo struct {
	kind string
	ms   int64
}

type servedKey struct {
	relay int
	slot  uint64
	hash  uint64
}

type damage int

const (
	damageNone damage = iota
	damageTruncate
	damageMalformed
	damageReset
	damageStall
)

type damageCtxKey struct{}

func (m *mock) inc(name string, n int64) {
	v, _ := m.counters.LoadOrStore(name, new(atomic.Int64))
	v.(*atomic.Int64).Add(n)
}

func (m *mock) stats() map[string]int64 {
	out := map[string]int64{}

	m.counters.Range(func(k, v any) bool {
		out[k.(string)] = v.(*atomic.Int64).Load()

		return true
	})

	out["bids_per_slot"] = m.bidsPerSlot.Load()
	out["load_bids"] = m.loadBids.Load()
	out["unix_ms"] = time.Now().UnixMilli()

	m.servedMu.Lock()
	hashes := map[[2]uint64]struct{}{}
	for k := range m.served {
		hashes[[2]uint64{k.slot, k.hash}] = struct{}{}
	}
	out["unique_bids_served"] = int64(len(m.served))
	out["unique_bid_hashes_served"] = int64(len(hashes))
	m.servedMu.Unlock()

	return out
}

func (m *mock) record(relay int, kind string, bids []bid) {
	if !m.track.Load() {
		return
	}

	m.servedMu.Lock()
	defer m.servedMu.Unlock()

	now := time.Now().UnixMilli()

	for _, b := range bids {
		k := servedKey{relay: relay, slot: b.slot, hash: b.hashSeed}
		if _, ok := m.served[k]; !ok {
			m.served[k] = servedInfo{kind: kind, ms: now}
		}
	}
}

func (m *mock) faultApplies(relay int) bool {
	mask := m.faultRelays.Load()

	return mask == 0 || mask&(1<<uint(relay)) != 0
}

const hangDuration = 15 * time.Second

func splitmix(x uint64) uint64 {
	x += 0x9e3779b97f4a7c15
	x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9
	x = (x ^ (x >> 27)) * 0x94d049bb133111eb

	return x ^ (x >> 31)
}

func appendHash(buf []byte, seed uint64, n int) []byte {
	buf = append(buf, '0', 'x')

	var word [8]byte

	for i := 0; i < n; i += 8 {
		seed = splitmix(seed + uint64(i))
		binary.BigEndian.PutUint64(word[:], seed)

		end := 8
		if n-i < 8 {
			end = n - i
		}

		buf = hex.AppendEncode(buf, word[:end])
	}

	return buf
}

func hexString(seed uint64, n int) string {
	return string(appendHash(nil, seed, n))
}

func (m *mock) slotStart(slot uint64) time.Time {
	return m.genesis.Add(time.Duration(slot) * m.slotDuration)
}

func (m *mock) currentSlot() uint64 {
	d := time.Since(m.genesis)
	if d < 0 {
		return 0
	}

	return uint64(d / m.slotDuration)
}

type bid struct {
	slot        uint64
	hashSeed    uint64
	builder     int
	value       uint64
	gasUsed     uint64
	numTx       uint64
	timestampMs int64
	optimistic  bool
}

func (m *mock) idleBid(slot uint64, i, n int) bid {
	seed := splitmix(slot*1_000_003 + uint64(i))
	window := m.slotDuration + m.slotDuration/2
	offset := window * time.Duration(i+1) / time.Duration(n)
	ts := m.slotStart(slot).Add(-m.slotDuration).Add(offset)

	return bid{
		slot:        slot,
		hashSeed:    seed,
		builder:     int(seed % uint64(len(m.builders))),
		value:       10_000_000_000_000_000 + uint64(i)*1_000_000_000_000 + seed%1_000_000_000,
		gasUsed:     10_000_000 + seed%25_000_000,
		numTx:       50 + seed%300,
		timestampMs: ts.UnixMilli(),
		optimistic:  seed%5 == 0,
	}
}

func (m *mock) appendBid(buf []byte, b bid) []byte {
	buf = append(buf, `{"slot":"`...)
	buf = strconv.AppendUint(buf, b.slot, 10)
	buf = append(buf, `","parent_hash":"`...)
	buf = appendHash(buf, b.slot*7+1, 32)
	buf = append(buf, `","block_hash":"`...)
	buf = appendHash(buf, b.hashSeed, 32)
	buf = append(buf, `","builder_pubkey":"`...)
	buf = append(buf, m.builders[b.builder]...)
	buf = append(buf, `","proposer_pubkey":"`...)
	buf = append(buf, m.validators[b.slot%uint64(len(m.validators))]...)
	buf = append(buf, `","proposer_fee_recipient":"`...)
	buf = append(buf, m.feeRecipients[b.slot%uint64(len(m.feeRecipients))]...)
	buf = append(buf, `","gas_limit":"36000000","gas_used":"`...)
	buf = strconv.AppendUint(buf, b.gasUsed, 10)
	buf = append(buf, `","value":"`...)
	buf = strconv.AppendUint(buf, b.value, 10)
	buf = append(buf, `","num_tx":"`...)
	buf = strconv.AppendUint(buf, b.numTx, 10)
	buf = append(buf, `","block_number":"`...)
	buf = strconv.AppendUint(buf, 20_000_000+b.slot, 10)
	buf = append(buf, `","timestamp":"`...)
	buf = strconv.AppendInt(buf, b.timestampMs/1000, 10)
	buf = append(buf, `","timestamp_ms":"`...)
	buf = strconv.AppendInt(buf, b.timestampMs, 10)
	buf = append(buf, `","optimistic_submission":`...)
	buf = strconv.AppendBool(buf, b.optimistic)
	buf = append(buf, '}')

	return buf
}

func queryUint(r *http.Request, key string) (uint64, bool) {
	v := r.URL.Query().Get(key)
	if v == "" {
		return 0, false
	}

	n, err := strconv.ParseUint(v, 10, 64)
	if err != nil {
		return 0, false
	}

	return n, true
}

func writeJSON(w http.ResponseWriter, body []byte) {
	w.Header().Set("Content-Type", "application/json")
	_, _ = w.Write(body)
}

func (m *mock) visibleIdleBids(slot uint64, now time.Time) []bid {
	n := int(m.bidsPerSlot.Load())
	out := make([]bid, 0, n)
	nowMs := now.UnixMilli()

	for i := 0; i < n; i++ {
		b := m.idleBid(slot, i, n)
		if b.timestampMs <= nowMs {
			out = append(out, b)
		}
	}

	return out
}

func (m *mock) handleBids(relay int) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		m.inc(fmt.Sprintf("relay%d_bid_requests", relay), 1)

		if ms := m.latencyMs.Load(); ms > 0 {
			select {
			case <-r.Context().Done():
				return
			case <-time.After(time.Duration(ms) * time.Millisecond):
			}
		}

		now := time.Now()
		current := m.currentSlot()
		limit, hasLimit := queryUint(r, "limit")
		buf := make([]byte, 0, 1<<16)
		buf = append(buf, '[')
		count := 0
		kind := "cursor"

		var emitted []bid

		emit := func(b bid) {
			if count > 0 {
				buf = append(buf, ',')
			}

			if m.relayUnique.Load() {
				b.hashSeed = splitmix(b.hashSeed ^ uint64(relay+1)<<48)
			}

			buf = m.appendBid(buf, b)
			count++

			if m.track.Load() {
				emitted = append(emitted, b)
			}
		}

		if slot, ok := queryUint(r, "slot"); ok {
			kind = "slot"

			if load := m.loadBids.Load(); load > 0 {
				kind = "load"
				seq := uint64(0)

				if !m.repeatBids.Load() {
					seqKey := fmt.Sprintf("%d:%d", relay, slot)
					v, _ := m.reqSeq.LoadOrStore(seqKey, new(atomic.Uint64))
					seq = v.(*atomic.Uint64).Add(1)
				}

				relayBits := uint64(relay) << 56
				if m.sharedBids.Load() {
					relayBits = 0
				}

				base := splitmix(relayBits ^ slot<<16 ^ seq)

				buf = make([]byte, 0, int(load)*720+2)
				buf = append(buf, '[')

				step := 1
				if m.selfDup.Load() {
					step = 2
				}

				for i := 0; i < int(load); i++ {
					b := m.idleBid(slot, (i/step)%200, 200)
					b.hashSeed = splitmix(base + uint64(i/step))
					b.builder = int(b.hashSeed % uint64(len(m.builders)))

					if count > 0 {
						buf = append(buf, ',')
					}

					buf = m.appendBid(buf, b)
					count++

					if m.track.Load() {
						emitted = append(emitted, b)
					}
				}
			} else if slot <= current+1 {
				for _, b := range m.visibleIdleBids(slot, now) {
					emit(b)
				}
			}
		} else {
			cursor := current
			if c, ok := queryUint(r, "cursor"); ok && c < cursor {
				cursor = c
			}

			if !hasLimit || limit == 0 {
				limit = 100
			}

			for s := cursor; count < int(limit); s-- {
				for _, b := range m.visibleIdleBids(s, now) {
					if count >= int(limit) {
						break
					}

					emit(b)
				}

				if s == 0 {
					break
				}
			}
		}

		buf = append(buf, ']')

		d, _ := r.Context().Value(damageCtxKey{}).(damage)
		if d != damageNone {
			m.deliverDamaged(w, r, d, buf)

			return
		}

		m.inc(fmt.Sprintf("relay%d_bids_served", relay), int64(count))
		m.inc("bids_served", int64(count))
		m.record(relay, kind, emitted)
		writeJSON(w, buf)
	}
}

func (m *mock) deliverDamaged(w http.ResponseWriter, r *http.Request, d damage, buf []byte) {
	half := buf[:len(buf)/2]

	w.Header().Set("Content-Type", "application/json")

	switch d {
	case damageTruncate:
		m.inc("injected_truncated", 1)
		_, _ = w.Write(half)
	case damageMalformed:
		m.inc("injected_malformed", 1)

		body := buf
		if i := strings.Index(string(buf), `"slot":"`); i >= 0 {
			end := strings.IndexByte(string(buf[i+8:]), '"')
			body = append(append(append([]byte{}, buf[:i+8]...), "not-a-slot"...), buf[i+8+end:]...)
		}

		_, _ = w.Write(body)
	case damageReset:
		m.inc("injected_reset", 1)
		w.Header().Set("Content-Length", strconv.Itoa(len(buf)))
		_, _ = w.Write(half)
	case damageStall:
		m.inc("injected_stall", 1)
		w.Header().Set("Content-Length", strconv.Itoa(len(buf)))
		_, _ = w.Write(half)

		if f, ok := w.(http.Flusher); ok {
			f.Flush()
		}

		select {
		case <-r.Context().Done():
		case <-time.After(hangDuration):
		}
	}
}

func (m *mock) delivered(relay int, slot uint64, now time.Time) bool {
	if now.Before(m.slotStart(slot).Add(m.slotDuration / 2)) {
		return false
	}

	return int(splitmix(slot)%uint64(m.numRelays)) == relay
}

func (m *mock) appendPayload(buf []byte, slot uint64) []byte {
	n := int(m.bidsPerSlot.Load())
	if n < 1 {
		n = 1
	}

	b := m.idleBid(slot, n-1, n)
	buf = append(buf, `{"slot":"`...)
	buf = strconv.AppendUint(buf, slot, 10)
	buf = append(buf, `","parent_hash":"`...)
	buf = appendHash(buf, slot*7+1, 32)
	buf = append(buf, `","block_hash":"`...)
	buf = appendHash(buf, b.hashSeed, 32)
	buf = append(buf, `","builder_pubkey":"`...)
	buf = append(buf, m.builders[b.builder]...)
	buf = append(buf, `","proposer_pubkey":"`...)
	buf = append(buf, m.validators[slot%uint64(len(m.validators))]...)
	buf = append(buf, `","proposer_fee_recipient":"`...)
	buf = append(buf, m.feeRecipients[slot%uint64(len(m.feeRecipients))]...)
	buf = append(buf, `","gas_limit":"36000000","gas_used":"`...)
	buf = strconv.AppendUint(buf, b.gasUsed, 10)
	buf = append(buf, `","value":"`...)
	buf = strconv.AppendUint(buf, b.value, 10)
	buf = append(buf, `","block_number":"`...)
	buf = strconv.AppendUint(buf, 20_000_000+slot, 10)
	buf = append(buf, `","num_tx":"`...)
	buf = strconv.AppendUint(buf, b.numTx, 10)
	buf = append(buf, `"}`...)

	return buf
}

func (m *mock) handlePayloads(relay int) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		m.inc(fmt.Sprintf("relay%d_payload_requests", relay), 1)

		now := time.Now()
		buf := []byte{'['}
		count := 0

		emit := func(slot uint64) {
			if count > 0 {
				buf = append(buf, ',')
			}

			buf = m.appendPayload(buf, slot)
			count++
		}

		if slot, ok := queryUint(r, "slot"); ok {
			if m.delivered(relay, slot, now) {
				emit(slot)
			}
		} else {
			cursor := m.currentSlot()
			if c, ok := queryUint(r, "cursor"); ok && c < cursor {
				cursor = c
			}

			limit, ok := queryUint(r, "limit")
			if !ok || limit == 0 {
				limit = 100
			}

			for s, scanned := cursor, 0; count < int(limit) && scanned < int(limit)*m.numRelays*4; s, scanned = s-1, scanned+1 {
				if m.delivered(relay, s, now) {
					emit(s)
				}

				if s == 0 {
					break
				}
			}
		}

		buf = append(buf, ']')
		m.inc("payloads_served", int64(count))
		writeJSON(w, buf)
	}
}

func (m *mock) handleRegistration(relay int) http.HandlerFunc {
	index := map[string]int{}
	for i, pk := range m.validators {
		index[pk] = i
	}

	return func(w http.ResponseWriter, r *http.Request) {
		m.inc(fmt.Sprintf("relay%d_registration_requests", relay), 1)

		pubkey := strings.ToLower(r.URL.Query().Get("pubkey"))

		i, ok := index[pubkey]
		if !ok || int64(splitmix(uint64(i)<<8|uint64(relay))%100) >= m.registeredPct.Load() {
			w.Header().Set("Content-Type", "application/json")
			w.WriteHeader(http.StatusBadRequest)
			_, _ = fmt.Fprintf(w, `{"code":400,"message":"no registration found for validator %s"}`, pubkey)

			return
		}

		ts := m.genesis.Add(time.Duration(splitmix(uint64(i))%3600) * time.Second).Unix()
		body := fmt.Sprintf(`{"message":{"fee_recipient":"%s","gas_limit":"36000000","timestamp":"%d","pubkey":"%s"},"signature":"%s"}`,
			m.feeRecipients[i%len(m.feeRecipients)], ts, pubkey, hexString(uint64(i)*31+uint64(relay), 96))
		m.inc("registrations_served", 1)
		writeJSON(w, []byte(body))
	}
}

func (m *mock) faulty(relay int, next http.HandlerFunc) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		if !m.faultApplies(relay) {
			next(w, r)

			return
		}

		roll := rand.Int64N(100)
		edge := m.failPct.Load()

		if roll < edge {
			m.inc("injected_5xx", 1)
			http.Error(w, `{"code":503,"message":"injected failure"}`, http.StatusServiceUnavailable)

			return
		}

		edge += m.timeoutPct.Load()
		if roll < edge {
			m.inc("injected_timeouts", 1)
			select {
			case <-r.Context().Done():
			case <-time.After(hangDuration):
			}

			return
		}

		for _, c := range []struct {
			pct *atomic.Int64
			d   damage
		}{
			{&m.truncatePct, damageTruncate},
			{&m.malformedPct, damageMalformed},
			{&m.resetPct, damageReset},
			{&m.stallPct, damageStall},
		} {
			edge += c.pct.Load()
			if roll < edge {
				next(w, r.WithContext(context.WithValue(r.Context(), damageCtxKey{}, c.d)))

				return
			}
		}

		next(w, r)
	}
}

func (m *mock) relayMux(relay int) *http.ServeMux {
	mux := http.NewServeMux()
	mux.HandleFunc("/relay/v1/data/bidtraces/builder_blocks_received", m.faulty(relay, m.handleBids(relay)))
	mux.HandleFunc("/relay/v1/data/bidtraces/proposer_payload_delivered", m.faulty(relay, m.handlePayloads(relay)))
	mux.HandleFunc("/relay/v1/data/validator_registration", m.faulty(relay, m.handleRegistration(relay)))
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		log.Printf("relay%d: unhandled %s %s", relay, r.Method, r.URL.String())
		http.NotFound(w, r)
	})

	return mux
}

func data(v any) []byte {
	b, _ := json.Marshal(map[string]any{"data": v})

	return b
}

func (m *mock) beaconMux() *http.ServeMux {
	mux := http.NewServeMux()
	zeroRoot := "0x" + strings.Repeat("00", 32)
	checkpoint := map[string]string{"epoch": "0", "root": zeroRoot}

	mux.HandleFunc("GET /eth/v1/node/version", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, data(map[string]string{"version": "Lighthouse/v8.0.0-mock/x86_64-linux"}))
	})
	mux.HandleFunc("GET /eth/v1/node/syncing", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, data(map[string]any{
			"head_slot": strconv.FormatUint(m.currentSlot(), 10), "sync_distance": "0",
			"is_syncing": false, "is_optimistic": false, "el_offline": false,
		}))
	})
	mux.HandleFunc("GET /eth/v1/node/health", func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	})
	mux.HandleFunc("GET /eth/v1/node/peers", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, []byte(`{"data":[],"meta":{"count":0}}`))
	})
	mux.HandleFunc("GET /eth/v1/node/peer_count", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, data(map[string]string{"disconnected": "0", "connecting": "0", "connected": "0", "disconnecting": "0"}))
	})
	mux.HandleFunc("GET /eth/v1/config/spec", func(w http.ResponseWriter, _ *http.Request) {
		m.inc("beacon_spec_requests", 1)
		writeJSON(w, data(map[string]string{
			"CONFIG_NAME":                      "mainnet",
			"PRESET_BASE":                      "mainnet",
			"SECONDS_PER_SLOT":                 strconv.FormatInt(int64(m.slotDuration/time.Second), 10),
			"SLOTS_PER_EPOCH":                  strconv.FormatUint(m.slotsPerEpoch, 10),
			"GENESIS_FORK_VERSION":             "0x00000000",
			"ALTAIR_FORK_VERSION":              "0x01000000",
			"ALTAIR_FORK_EPOCH":                "0",
			"BELLATRIX_FORK_VERSION":           "0x02000000",
			"BELLATRIX_FORK_EPOCH":             "0",
			"CAPELLA_FORK_VERSION":             "0x03000000",
			"CAPELLA_FORK_EPOCH":               "0",
			"DENEB_FORK_VERSION":               "0x04000000",
			"DENEB_FORK_EPOCH":                 "0",
			"ELECTRA_FORK_VERSION":             "0x05000000",
			"ELECTRA_FORK_EPOCH":               "0",
			"DEPOSIT_CHAIN_ID":                 "1",
			"DEPOSIT_NETWORK_ID":               "1",
			"DEPOSIT_CONTRACT_ADDRESS":         "0x00000000219ab540356cbb839cbe05303d7705fa",
			"SECONDS_PER_ETH1_BLOCK":           "14",
			"MAX_VALIDATORS_PER_COMMITTEE":     "2048",
			"MAX_COMMITTEES_PER_SLOT":          "64",
			"TARGET_COMMITTEE_SIZE":            "128",
			"EPOCHS_PER_SYNC_COMMITTEE_PERIOD": "256",
			"SYNC_COMMITTEE_SIZE":              "512",
		}))
	})
	mux.HandleFunc("GET /eth/v1/config/deposit_contract", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, data(map[string]string{"chain_id": "1", "address": "0x00000000219ab540356cbb839cbe05303d7705fa"}))
	})
	mux.HandleFunc("GET /eth/v1/config/fork_schedule", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, data([]map[string]string{{"previous_version": "0x00000000", "current_version": "0x00000000", "epoch": "0"}}))
	})
	mux.HandleFunc("GET /eth/v1/beacon/genesis", func(w http.ResponseWriter, _ *http.Request) {
		m.inc("beacon_genesis_requests", 1)
		writeJSON(w, data(map[string]string{
			"genesis_time":            strconv.FormatInt(m.genesis.Unix(), 10),
			"genesis_validators_root": "0x4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95",
			"genesis_fork_version":    "0x00000000",
		}))
	})
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/finality_checkpoints", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, data(map[string]any{"previous_justified": checkpoint, "current_justified": checkpoint, "finalized": checkpoint}))
	})
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/fork", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, data(map[string]string{"previous_version": "0x00000000", "current_version": "0x00000000", "epoch": "0"}))
	})

	var (
		validatorsOnce sync.Once
		validatorsJSON []byte
	)

	validators := func(w http.ResponseWriter, _ *http.Request) {
		m.inc("beacon_validators_requests", 1)
		validatorsOnce.Do(func() { validatorsJSON = m.validatorsJSON() })
		writeJSON(w, validatorsJSON)
	}
	var (
		stateOnce, sszOnce, jsonOnce sync.Once
		state                        *phase0.BeaconState
		stateJSON, stateSSZ          []byte
	)

	mux.HandleFunc("GET /eth/v2/debug/beacon/states/{state}", func(w http.ResponseWriter, r *http.Request) {
		m.inc("beacon_state_requests", 1)
		stateOnce.Do(func() { state = m.beaconState() })
		w.Header().Set("Eth-Consensus-Version", "phase0")

		if strings.Contains(r.Header.Get("Accept"), "application/octet-stream") {
			sszOnce.Do(func() {
				b, err := state.MarshalSSZ()
				if err != nil {
					log.Printf("failed to marshal beacon state as SSZ: %v", err)
				}

				stateSSZ = b
			})
			m.inc("beacon_state_ssz_requests", 1)
			w.Header().Set("Content-Type", "application/octet-stream")
			_, _ = w.Write(stateSSZ)

			return
		}

		jsonOnce.Do(func() {
			b, err := json.Marshal(map[string]any{"version": "phase0", "execution_optimistic": false, "finalized": false, "data": state})
			if err != nil {
				log.Printf("failed to marshal beacon state: %v", err)
			}

			stateJSON = b
		})
		writeJSON(w, stateJSON)
	})
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/validators", validators)
	mux.HandleFunc("POST /eth/v1/beacon/states/{state}/validators", validators)

	mux.HandleFunc("GET /mock/stats", func(w http.ResponseWriter, _ *http.Request) {
		b, _ := json.Marshal(m.stats())
		writeJSON(w, b)
	})
	mux.HandleFunc("POST /mock/reset", func(w http.ResponseWriter, _ *http.Request) {
		m.counters.Range(func(k, _ any) bool {
			m.counters.Delete(k)

			return true
		})
		w.WriteHeader(http.StatusOK)
	})
	mux.HandleFunc("POST /mock/mode", func(w http.ResponseWriter, r *http.Request) {
		if v, ok := queryUint(r, "bids"); ok {
			m.bidsPerSlot.Store(int64(v))
		}

		if v, ok := queryUint(r, "load"); ok {
			m.loadBids.Store(int64(v))
		}

		if v, ok := queryUint(r, "registered_pct"); ok {
			m.registeredPct.Store(int64(v))
		}

		if v, ok := queryUint(r, "fail_pct"); ok {
			m.failPct.Store(int64(v))
		}

		if v, ok := queryUint(r, "timeout_pct"); ok {
			m.timeoutPct.Store(int64(v))
		}

		for key, dst := range map[string]*atomic.Int64{
			"truncate_pct":  &m.truncatePct,
			"malformed_pct": &m.malformedPct,
			"reset_pct":     &m.resetPct,
			"stall_pct":     &m.stallPct,
			"latency_ms":    &m.latencyMs,
		} {
			if v, ok := queryUint(r, key); ok {
				dst.Store(int64(v))
			}
		}

		for key, dst := range map[string]*atomic.Bool{
			"relay_unique": &m.relayUnique,
			"repeat":       &m.repeatBids,
			"shared":       &m.sharedBids,
			"self_dup":     &m.selfDup,
			"track":        &m.track,
		} {
			if v, ok := queryUint(r, key); ok {
				dst.Store(v != 0)
			}
		}

		if r.URL.Query().Has("fault_relays") {
			var mask uint64

			for _, s := range strings.Split(r.URL.Query().Get("fault_relays"), ",") {
				if n, err := strconv.ParseUint(strings.TrimSpace(s), 10, 6); err == nil {
					mask |= 1 << n
				}
			}

			m.faultRelays.Store(mask)
		}

		b, _ := json.Marshal(m.stats())
		writeJSON(w, b)
	})
	mux.HandleFunc("POST /mock/served/reset", func(w http.ResponseWriter, _ *http.Request) {
		m.servedMu.Lock()
		m.served = map[servedKey]servedInfo{}
		m.servedMu.Unlock()
		w.WriteHeader(http.StatusOK)
	})
	mux.HandleFunc("GET /mock/served", func(w http.ResponseWriter, _ *http.Request) {
		m.servedMu.Lock()
		buf := make([]byte, 0, len(m.served)*96)

		for k, info := range m.served {
			buf = strconv.AppendInt(buf, int64(k.relay), 10)
			buf = append(buf, '\t')
			buf = strconv.AppendUint(buf, k.slot, 10)
			buf = append(buf, '\t')
			buf = appendHash(buf, k.hash, 32)
			buf = append(buf, '\t')
			buf = append(buf, info.kind...)
			buf = append(buf, '\t')
			buf = strconv.AppendInt(buf, info.ms, 10)
			buf = append(buf, '\n')
		}

		m.servedMu.Unlock()
		w.Header().Set("Content-Type", "text/plain")
		_, _ = w.Write(buf)
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		log.Printf("beacon: unhandled %s %s", r.Method, r.URL.String())
		http.NotFound(w, r)
	})

	return mux
}

func (m *mock) validatorsJSON() []byte {
	buf := make([]byte, 0, len(m.validators)*400+64)
	buf = append(buf, `{"execution_optimistic":false,"finalized":false,"data":[`...)

	for i, pk := range m.validators {
		if i > 0 {
			buf = append(buf, ',')
		}

		buf = append(buf, `{"index":"`...)
		buf = strconv.AppendInt(buf, int64(i), 10)
		buf = append(buf, `","balance":"32000000000","status":"active_ongoing","validator":{"pubkey":"`...)
		buf = append(buf, pk...)
		buf = append(buf, `","withdrawal_credentials":"`...)
		buf = appendHash(buf, uint64(i)+99, 32)
		buf = append(buf, `","effective_balance":"32000000000","slashed":false,"activation_eligibility_epoch":"0",`+
			`"activation_epoch":"0","exit_epoch":"18446744073709551615","withdrawable_epoch":"18446744073709551615"}}`...)
	}

	return append(buf, "]}"...)
}

func (m *mock) beaconState() *phase0.BeaconState {
	root := func(seed uint64) phase0.Root {
		var r phase0.Root

		b, _ := hex.DecodeString(hexString(seed, 32)[2:])
		copy(r[:], b)

		return r
	}
	roots := func(n int) []phase0.Root {
		return make([]phase0.Root, n)
	}
	checkpoint := &phase0.Checkpoint{Epoch: 0, Root: phase0.Root{}}
	state := &phase0.BeaconState{
		GenesisTime:                 uint64(m.genesis.Unix()),
		GenesisValidatorsRoot:       root(1),
		Slot:                        phase0.Slot(m.currentSlot()),
		Fork:                        &phase0.Fork{},
		LatestBlockHeader:           &phase0.BeaconBlockHeader{},
		BlockRoots:                  roots(8192),
		StateRoots:                  roots(8192),
		HistoricalRoots:             []phase0.Root{},
		ETH1Data:                    &phase0.ETH1Data{DepositRoot: root(2), BlockHash: make([]byte, 32)},
		ETH1DataVotes:               []*phase0.ETH1Data{},
		RANDAOMixes:                 roots(65536),
		Slashings:                   make([]phase0.Gwei, 8192),
		PreviousEpochAttestations:   []*phase0.PendingAttestation{},
		CurrentEpochAttestations:    []*phase0.PendingAttestation{},
		JustificationBits:           bitfield.NewBitvector4(),
		PreviousJustifiedCheckpoint: checkpoint,
		CurrentJustifiedCheckpoint:  checkpoint,
		FinalizedCheckpoint:         checkpoint,
	}

	for i, pk := range m.validators {
		var key phase0.BLSPubKey

		b, _ := hex.DecodeString(pk[2:])
		copy(key[:], b)

		wc, _ := hex.DecodeString(hexString(uint64(i)+99, 32)[2:])
		state.Validators = append(state.Validators, &phase0.Validator{
			PublicKey:                  key,
			WithdrawalCredentials:      wc,
			EffectiveBalance:           32_000_000_000,
			ActivationEligibilityEpoch: 0,
			ActivationEpoch:            0,
			ExitEpoch:                  phase0.Epoch(^uint64(0)),
			WithdrawableEpoch:          phase0.Epoch(^uint64(0)),
		})
		state.Balances = append(state.Balances, 32_000_000_000)
	}

	for i := 0; i < m.exitedValidators; i++ {
		var key phase0.BLSPubKey

		b, _ := hex.DecodeString(hexString(uint64(i)+5_000_000, 48)[2:])
		copy(key[:], b)

		wc, _ := hex.DecodeString(hexString(uint64(i)+6_000_000, 32)[2:])
		state.Validators = append(state.Validators, &phase0.Validator{
			PublicKey:                  key,
			WithdrawalCredentials:      wc,
			ActivationEligibilityEpoch: 0,
			ActivationEpoch:            0,
			ExitEpoch:                  0,
			WithdrawableEpoch:          0,
		})
		state.Balances = append(state.Balances, 0)
	}

	return state
}

func main() {
	relayPorts := flag.String("relays", "26101,26102,26103,26104", "comma separated relay listen ports (one relay per port)")
	host := flag.String("host", "127.0.0.1", "listen host")
	beaconPort := flag.Int("beacon-port", 26110, "beacon API and control port")
	genesis := flag.Int64("genesis", 1764547200, "genesis unix time")
	secondsPerSlot := flag.Int("seconds-per-slot", 12, "seconds per slot")
	slotsPerEpoch := flag.Uint64("slots-per-epoch", 32, "slots per epoch")
	bids := flag.Int64("bids", 100, "idle bids per slot per relay")
	numBuilders := flag.Int("builders", 40, "number of builders")
	numValidators := flag.Int("validators", 2000, "number of active validators")
	registeredPct := flag.Int64("registered-pct", 80, "percentage of validators registered at each relay")
	exitedValidators := flag.Int("exited-validators", 0, "exited validators added to the beacon state registry after the active ones")
	flag.Parse()

	ports := strings.Split(*relayPorts, ",")
	sort.Strings(ports)

	m := &mock{
		genesis:       time.Unix(*genesis, 0),
		slotDuration:  time.Duration(*secondsPerSlot) * time.Second,
		slotsPerEpoch: *slotsPerEpoch,
		numRelays:     len(ports),
		served:        map[servedKey]servedInfo{},
	}
	m.bidsPerSlot.Store(*bids)
	m.registeredPct.Store(*registeredPct)
	m.exitedValidators = *exitedValidators

	for i := 0; i < *numBuilders; i++ {
		m.builders = append(m.builders, hexString(uint64(i)+1_000_000, 48))
	}

	for i := 0; i < *numValidators; i++ {
		m.validators = append(m.validators, hexString(uint64(i)+2_000_000, 48))
	}

	for i := 0; i < 64; i++ {
		m.feeRecipients = append(m.feeRecipients, hexString(uint64(i)+3_000_000, 20))
	}

	for i, port := range ports {
		addr := fmt.Sprintf("%s:%s", *host, strings.TrimSpace(port))
		srv := &http.Server{Addr: addr, Handler: m.relayMux(i), ReadHeaderTimeout: 10 * time.Second}

		go func() {
			log.Printf("relay%d listening on %s", i, addr)
			log.Fatal(srv.ListenAndServe())
		}()
	}

	addr := fmt.Sprintf("%s:%d", *host, *beaconPort)
	log.Printf("beacon/control listening on %s", addr)
	srv := &http.Server{Addr: addr, Handler: m.beaconMux(), ReadHeaderTimeout: 10 * time.Second}
	log.Fatal(srv.ListenAndServe())
}
