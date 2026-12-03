package main

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"strings"
	"time"

	"github.com/ethereum/go-ethereum/common"
	gcrypto "github.com/ethereum/go-ethereum/crypto"
	"github.com/ethereum/go-ethereum/p2p/enode"
	"github.com/ethereum/go-ethereum/p2p/enr"
	"github.com/ethpandaops/ethcore/pkg/ethereum"
	"github.com/ethpandaops/go-eth2-client/spec/phase0"
)

const farFuture = uint64(18446744073709551615)

type chain struct {
	genesisTime    time.Time
	secondsPerSlot uint64
	slotsPerEpoch  uint64
	gvr            [32]byte
	forkVersion    [4]byte
	nextVersion    [4]byte
	forkDigest     [4]byte

	elNetworkID  uint64
	elGenesis    common.Hash
	elHead       common.Hash
	elHeadNumber uint64
	elForkID     forkID

	identityENR string
}

func newChain() *chain {
	c := &chain{
		genesisTime:    time.Unix((time.Now().Add(-72*time.Hour).Unix()/12)*12, 0),
		secondsPerSlot: 12,
		slotsPerEpoch:  32,
		forkVersion:    [4]byte{0x05, 0, 0, 0},
		nextVersion:    [4]byte{0x06, 0, 0, 0},
		elNetworkID:    1,
		elGenesis:      common.HexToHash("0xd4e56740f876aef8c010b86a40d5f56745a118d0906a34e69aec8c0db1cb8fa3"),
		elHead:         common.HexToHash("0x9b83c12c69edb74f6c8dd5d052765c1adf940e320bd1291696e6fa07829eee71"),
		elHeadNumber:   23000000,
		elForkID:       forkID{Hash: [4]byte{0xc3, 0x76, 0xcf, 0x8b}, Next: 1764798551},
	}

	gvr, _ := hex.DecodeString("4b363db94e286120d76eb905340fdd4e54bfe9f06bf33ff6cf5ad27f511bfe95")
	copy(c.gvr[:], gvr)

	c.forkDigest = ethereum.ComputeForkDigest(phase0.Root(c.gvr), phase0.Version(c.forkVersion), nil)

	key, _ := gcrypto.GenerateKey()
	db, _ := enode.OpenDB("")
	ln := enode.NewLocalNode(db, key)
	ln.Set(enr.IPv4{127, 0, 0, 1})
	ln.Set(enr.UDP(9000))
	ln.Set(enr.TCP(9000))
	c.identityENR = ln.Node().String()

	return c
}

func (c *chain) enrForkID() []byte {
	out := make([]byte, 16)
	copy(out[0:4], c.forkDigest[:])
	copy(out[4:8], c.nextVersion[:])
	binary.LittleEndian.PutUint64(out[8:], farFuture)

	return out
}

func (c *chain) headSlot() uint64 {
	return uint64(time.Since(c.genesisTime).Seconds()) / c.secondsPerSlot
}

func (c *chain) finalizedEpoch() uint64 {
	return c.headSlot()/c.slotsPerEpoch - 2
}

func root(label string, n uint64) [32]byte {
	b := make([]byte, 8)
	binary.BigEndian.PutUint64(b, n)

	return sha256.Sum256(append([]byte(label), b...))
}

func (c *chain) headRoot() [32]byte { return root("head", c.headSlot()) }

func (c *chain) finalizedRoot() [32]byte { return root("finalized", c.finalizedEpoch()) }

func hexb(b []byte) string { return "0x" + hex.EncodeToString(b) }

func (c *chain) spec() map[string]string {
	return map[string]string{
		"CONFIG_NAME":                           "mainnet",
		"PRESET_BASE":                           "mainnet",
		"DEPOSIT_CHAIN_ID":                      "1",
		"DEPOSIT_NETWORK_ID":                    "1",
		"DEPOSIT_CONTRACT_ADDRESS":              "0x00000000219ab540356cbb839cbe05303d7705fa",
		"SECONDS_PER_SLOT":                      fmt.Sprint(c.secondsPerSlot),
		"SLOTS_PER_EPOCH":                       fmt.Sprint(c.slotsPerEpoch),
		"SECONDS_PER_ETH1_BLOCK":                "14",
		"MIN_GENESIS_TIME":                      "1606824000",
		"MIN_GENESIS_ACTIVE_VALIDATOR_COUNT":    "16384",
		"GENESIS_DELAY":                         "604800",
		"GENESIS_FORK_VERSION":                  "0x00000000",
		"ALTAIR_FORK_VERSION":                   "0x01000000",
		"ALTAIR_FORK_EPOCH":                     "0",
		"BELLATRIX_FORK_VERSION":                "0x02000000",
		"BELLATRIX_FORK_EPOCH":                  "0",
		"CAPELLA_FORK_VERSION":                  "0x03000000",
		"CAPELLA_FORK_EPOCH":                    "0",
		"DENEB_FORK_VERSION":                    "0x04000000",
		"DENEB_FORK_EPOCH":                      "0",
		"ELECTRA_FORK_VERSION":                  hexb(c.forkVersion[:]),
		"ELECTRA_FORK_EPOCH":                    "0",
		"FULU_FORK_VERSION":                     hexb(c.nextVersion[:]),
		"FULU_FORK_EPOCH":                       fmt.Sprint(farFuture),
		"TERMINAL_TOTAL_DIFFICULTY":             "58750000000000000000000",
		"BASE_REWARD_FACTOR":                    "64",
		"EFFECTIVE_BALANCE_INCREMENT":           "1000000000",
		"EPOCHS_PER_SYNC_COMMITTEE_PERIOD":      "256",
		"MAX_ATTESTATIONS":                      "128",
		"MAX_DEPOSITS":                          "16",
		"MAX_EFFECTIVE_BALANCE":                 "32000000000",
		"MAX_VALIDATORS_PER_COMMITTEE":          "2048",
		"MIN_SYNC_COMMITTEE_PARTICIPANTS":       "1",
		"SAFE_SLOTS_TO_UPDATE_JUSTIFIED":        "8",
		"TARGET_COMMITTEE_SIZE":                 "128",
		"SYNC_COMMITTEE_SIZE":                   "512",
		"MAX_BLOBS_PER_BLOCK":                   "6",
		"MAX_BLOBS_PER_BLOCK_ELECTRA":           "9",
		"EPOCHS_PER_HISTORICAL_VECTOR":          "65536",
		"SLOTS_PER_HISTORICAL_ROOT":             "8192",
		"INACTIVITY_PENALTY_QUOTIENT":           "67108864",
		"MIN_SLASHING_PENALTY_QUOTIENT":         "128",
		"PROPORTIONAL_SLASHING_MULTIPLIER":      "1",
		"MAX_COMMITTEES_PER_SLOT":               "64",
		"SHUFFLE_ROUND_COUNT":                   "90",
		"MIN_SEED_LOOKAHEAD":                    "1",
		"MAX_SEED_LOOKAHEAD":                    "4",
		"EPOCHS_PER_ETH1_VOTING_PERIOD":         "64",
		"MIN_EPOCHS_TO_INACTIVITY_PENALTY":      "4",
		"EPOCHS_PER_SLASHINGS_VECTOR":           "8192",
		"HISTORICAL_ROOTS_LIMIT":                "16777216",
		"VALIDATOR_REGISTRY_LIMIT":              "1099511627776",
		"MIN_DEPOSIT_AMOUNT":                    "1000000000",
		"EJECTION_BALANCE":                      "16000000000",
		"MIN_PER_EPOCH_CHURN_LIMIT":             "4",
		"CHURN_LIMIT_QUOTIENT":                  "65536",
		"MIN_VALIDATOR_WITHDRAWABILITY_DELAY":   "256",
		"SHARD_COMMITTEE_PERIOD":                "256",
		"ETH1_FOLLOW_DISTANCE":                  "2048",
		"MAX_PROPOSER_SLASHINGS":                "16",
		"MAX_ATTESTER_SLASHINGS":                "2",
		"MAX_VOLUNTARY_EXITS":                   "16",
		"MAX_BLS_TO_EXECUTION_CHANGES":          "16",
		"MAX_WITHDRAWALS_PER_PAYLOAD":           "16",
		"MAX_BLOB_COMMITMENTS_PER_BLOCK":        "4096",
		"FIELD_ELEMENTS_PER_BLOB":               "4096",
		"HYSTERESIS_QUOTIENT":                   "4",
		"HYSTERESIS_DOWNWARD_MULTIPLIER":        "1",
		"HYSTERESIS_UPWARD_MULTIPLIER":          "5",
		"WHISTLEBLOWER_REWARD_QUOTIENT":         "512",
		"PROPOSER_REWARD_QUOTIENT":              "8",
		"DOMAIN_BEACON_PROPOSER":                "0x00000000",
		"DOMAIN_BEACON_ATTESTER":                "0x01000000",
		"DOMAIN_RANDAO":                         "0x02000000",
		"DOMAIN_DEPOSIT":                        "0x03000000",
		"DOMAIN_VOLUNTARY_EXIT":                 "0x04000000",
		"DOMAIN_SELECTION_PROOF":                "0x05000000",
		"DOMAIN_AGGREGATE_AND_PROOF":            "0x06000000",
		"DOMAIN_SYNC_COMMITTEE":                 "0x07000000",
		"DOMAIN_APPLICATION_MASK":               "0x00000001",
		"TARGET_AGGREGATORS_PER_COMMITTEE":      "16",
		"INACTIVITY_SCORE_BIAS":                 "4",
		"INACTIVITY_SCORE_RECOVERY_RATE":        "16",
		"MAX_REQUEST_BLOCKS":                    "1024",
		"MAX_REQUEST_BLOCKS_DENEB":              "128",
		"MIN_EPOCHS_FOR_BLOCK_REQUESTS":         "33024",
		"MIN_EPOCHS_FOR_BLOB_SIDECARS_REQUESTS": "4096",
	}
}

func writeJSON(w http.ResponseWriter, v any) {
	w.Header().Set("Content-Type", "application/json")
	_ = json.NewEncoder(w).Encode(v)
}

func (c *chain) serveBeacon(addr string) {
	mux := http.NewServeMux()

	mux.HandleFunc("/eth/v1/node/version", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": map[string]string{"version": "Lighthouse/v8.0.0-mock/x86_64-linux"}})
	})
	mux.HandleFunc("/eth/v1/node/health", func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(http.StatusOK)
	})
	mux.HandleFunc("/eth/v1/node/syncing", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": map[string]any{
			"head_slot": fmt.Sprint(c.headSlot()), "sync_distance": "0", "is_syncing": false, "is_optimistic": false, "el_offline": false,
		}})
	})
	mux.HandleFunc("/eth/v1/node/identity", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": map[string]any{
			"peer_id":             "16Uiu2HAmMockBeaconNode",
			"enr":                 c.identityENR,
			"p2p_addresses":       []string{"/ip4/127.0.0.1/tcp/9000"},
			"discovery_addresses": []string{"/ip4/127.0.0.1/udp/9000"},
			"metadata":            map[string]any{"seq_number": "1", "attnets": "0x0000000000000000", "syncnets": "0x00"},
		}})
	})
	mux.HandleFunc("/eth/v1/node/peers", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": []any{}, "meta": map[string]any{"count": 0}})
	})
	mux.HandleFunc("/eth/v1/node/peer_count", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": map[string]string{"disconnected": "0", "connecting": "0", "connected": "0", "disconnecting": "0"}})
	})
	mux.HandleFunc("/eth/v1/config/spec", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": c.spec()})
	})
	mux.HandleFunc("/eth/v1/config/deposit_contract", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": map[string]string{"chain_id": "1", "address": "0x00000000219ab540356cbb839cbe05303d7705fa"}})
	})
	mux.HandleFunc("/eth/v1/config/fork_schedule", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": []map[string]string{
			{"previous_version": "0x04000000", "current_version": hexb(c.forkVersion[:]), "epoch": "0"},
		}})
	})
	mux.HandleFunc("/eth/v1/beacon/genesis", func(w http.ResponseWriter, _ *http.Request) {
		writeJSON(w, map[string]any{"data": map[string]string{
			"genesis_time":            fmt.Sprint(c.genesisTime.Unix()),
			"genesis_validators_root": hexb(c.gvr[:]),
			"genesis_fork_version":    "0x00000000",
		}})
	})
	mux.HandleFunc("/eth/v1/beacon/states/", func(w http.ResponseWriter, r *http.Request) {
		switch {
		case strings.HasSuffix(r.URL.Path, "/finality_checkpoints"):
			fe := c.finalizedEpoch()
			fr := c.finalizedRoot()
			jr := root("finalized", fe+1)
			writeJSON(w, map[string]any{"execution_optimistic": false, "finalized": true, "data": map[string]any{
				"previous_justified": map[string]string{"epoch": fmt.Sprint(fe), "root": hexb(fr[:])},
				"current_justified":  map[string]string{"epoch": fmt.Sprint(fe + 1), "root": hexb(jr[:])},
				"finalized":          map[string]string{"epoch": fmt.Sprint(fe), "root": hexb(fr[:])},
			}})
		case strings.HasSuffix(r.URL.Path, "/fork"):
			writeJSON(w, map[string]any{"data": map[string]string{"previous_version": "0x04000000", "current_version": hexb(c.forkVersion[:]), "epoch": "0"}})
		default:
			fmt.Fprintln(os.Stderr, "beacon mock: unhandled", r.URL.String())
			http.NotFound(w, r)
		}
	})
	mux.HandleFunc("/eth/v1/beacon/headers/", func(w http.ResponseWriter, _ *http.Request) {
		slot := c.headSlot()
		hr := c.headRoot()
		pr := root("head", slot-1)
		sr := root("state", slot)
		zero := make([]byte, 96)
		writeJSON(w, map[string]any{"execution_optimistic": false, "finalized": false, "data": map[string]any{
			"root":      hexb(hr[:]),
			"canonical": true,
			"header": map[string]any{
				"message": map[string]string{
					"slot": fmt.Sprint(slot), "proposer_index": "1", "parent_root": hexb(pr[:]), "state_root": hexb(sr[:]), "body_root": hexb(sr[:]),
				},
				"signature": hexb(zero),
			},
		}})
	})
	mux.HandleFunc("/eth/v1/events", func(w http.ResponseWriter, r *http.Request) {
		flusher, ok := w.(http.Flusher)
		if !ok {
			return
		}

		w.Header().Set("Content-Type", "text/event-stream")
		w.WriteHeader(http.StatusOK)
		flusher.Flush()

		ticker := time.NewTicker(time.Duration(c.secondsPerSlot) * time.Second)
		defer ticker.Stop()

		for {
			select {
			case <-r.Context().Done():
				return
			case <-ticker.C:
				slot := c.headSlot()
				hr := c.headRoot()
				sr := root("state", slot)
				data, _ := json.Marshal(map[string]any{
					"slot": fmt.Sprint(slot), "block": hexb(hr[:]), "state": hexb(sr[:]), "epoch_transition": false,
					"previous_duty_dependent_root": hexb(sr[:]), "current_duty_dependent_root": hexb(sr[:]), "execution_optimistic": false,
				})
				fmt.Fprintf(w, "event: head\ndata: %s\n\n", data)
				flusher.Flush()
			}
		}
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		fmt.Fprintln(os.Stderr, "beacon mock: unhandled", r.URL.String())
		http.NotFound(w, r)
	})

	if err := http.ListenAndServe(addr, mux); err != nil {
		fmt.Fprintln(os.Stderr, "beacon:", err)
		os.Exit(1)
	}
}
