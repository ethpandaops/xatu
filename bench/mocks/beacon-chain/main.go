// Command beacon-chain serves a synthetic beacon chain for cannon benchmarks.
package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"log"
	"net/http"
	"strconv"
	"sync/atomic"
	"time"
)

func main() {
	addr := flag.String("addr", "127.0.0.1:5052", "listen address")
	secondsPerSlot := flag.Uint64("seconds-per-slot", 1, "SECONDS_PER_SLOT")
	headEpoch := flag.Uint64("head-epoch", 2000, "epoch the wall clock is in at startup")
	anchorEpoch := flag.Uint64("anchor-epoch", 0, "first epoch with blocks")
	finalized := flag.Int64("finalized-epoch", -1, "frozen finalized epoch (-1 follows the wall clock)")
	validators := flag.Uint64("validators", 100000, "number of validators")
	electraEpoch := flag.Uint64("electra-epoch", farFutureEpoch, "ELECTRA_FORK_EPOCH")
	fuluEpoch := flag.Uint64("fulu-epoch", farFutureEpoch, "FULU_FORK_EPOCH")
	altairEpoch := flag.Uint64("altair-epoch", 0, "ALTAIR to DENEB_FORK_EPOCH: phase0 blocks and states before it, Deneb from it")
	gloasEpoch := flag.Uint64("gloas-epoch", farFutureEpoch, "GLOAS_FORK_EPOCH")
	duplicateBlobs := flag.Bool("duplicate-blob-commitments", false, "some Gloas blocks commit to a blob twice, and /eth/v1/beacon/blobs returns it once, as Teku does")
	missingEnvelope := flag.Uint64("missing-envelope-slot", 0, "a slot whose revealed payload envelope the mock fails to serve (404)")
	chainID := flag.Uint64("chain-id", 7011893082, "DEPOSIT_CHAIN_ID")
	version := flag.String("node-version", "Lighthouse/v8.0.0-mock/x86_64-linux", "node version")
	genesisTime := flag.Int64("genesis-time", 0, "genesis unix time (0 places the wall clock in -head-epoch at startup)")
	flag.Parse()

	now := time.Now()
	slotDuration := time.Duration(*secondsPerSlot) * time.Second
	genesis := now.Add(-time.Duration(*headEpoch*slotsPerEpoch) * slotDuration).Truncate(time.Second)
	if *genesisTime != 0 {
		genesis = time.Unix(*genesisTime, 0)
	}

	start := time.Now()
	p := newPools(*chainID)
	forks := forkEpochs{altair: *altairEpoch, electra: *electraEpoch, fulu: *fuluEpoch, gloas: *gloasEpoch}
	c := newChain(genesis, *secondsPerSlot, *validators, *chainID, *anchorEpoch*slotsPerEpoch, forks, p)
	c.finalized.Store(*finalized)
	c.duplicateBlobs = *duplicateBlobs
	log.Printf("pools ready in %s", time.Since(start))

	c.ensure(c.currentSlot())
	log.Printf("chain ready in %s: genesis=%d head_slot=%d", time.Since(start), genesis.Unix(), c.currentSlot())

	go func() {
		for range time.Tick(slotDuration / 2) {
			c.ensure(c.currentSlot())
		}
	}()

	s := newServer(c)
	s.missingEnvelope = *missingEnvelope
	mux := http.NewServeMux()

	spec := specMap(*secondsPerSlot, forks, *chainID)
	specJSON, _ := json.Marshal(map[string]any{"data": spec})
	gvr := hashU64("genesis-validators-root", *chainID)

	mux.HandleFunc("GET /eth/v1/config/spec", func(w http.ResponseWriter, _ *http.Request) { writeJSON(w, "", specJSON) })
	mux.HandleFunc("GET /eth/v1/config/fork_schedule", func(w http.ResponseWriter, _ *http.Request) {
		writeData(w, "", forkSchedule(forks))
	})
	mux.HandleFunc("GET /eth/v1/config/deposit_contract", func(w http.ResponseWriter, _ *http.Request) {
		writeData(w, "", map[string]string{"chain_id": u(*chainID), "address": "0x00000000219ab540356cbb839cbe05303d7705fa"})
	})
	mux.HandleFunc("GET /eth/v1/beacon/genesis", func(w http.ResponseWriter, _ *http.Request) {
		writeData(w, "", map[string]string{"genesis_time": u(uint64(genesis.Unix())), "genesis_validators_root": hexs(gvr[:]), "genesis_fork_version": "0x00000000"})
	})
	mux.HandleFunc("GET /eth/v1/node/version", func(w http.ResponseWriter, _ *http.Request) {
		writeData(w, "", map[string]string{"version": *version})
	})
	mux.HandleFunc("GET /eth/v1/node/syncing", func(w http.ResponseWriter, _ *http.Request) {
		writeData(w, "", map[string]any{"head_slot": u(s.headSlot()), "sync_distance": "0", "is_syncing": false, "is_optimistic": false, "el_offline": false})
	})
	mux.HandleFunc("GET /eth/v1/node/health", func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusOK) })
	mux.HandleFunc("GET /eth/v1/node/peers", func(w http.ResponseWriter, _ *http.Request) {
		_, _ = w.Write([]byte(`{"data":[],"meta":{"count":0}}`))
	})
	mux.HandleFunc("GET /eth/v1/node/peer_count", func(w http.ResponseWriter, _ *http.Request) {
		writeData(w, "", map[string]string{"disconnected": "0", "connecting": "0", "connected": "50", "disconnecting": "0"})
	})

	mux.HandleFunc("GET /eth/v2/beacon/blocks/{id}", s.handleBlock)
	mux.HandleFunc("GET /eth/v1/beacon/blocks/{id}/root", s.handleBlockRoot)
	mux.HandleFunc("GET /eth/v1/beacon/headers/{id}", s.handleHeader)
	mux.HandleFunc("GET /eth/v1/beacon/blob_sidecars/{id}", s.handleBlobSidecars)
	mux.HandleFunc("GET /eth/v1/beacon/execution_payload_envelopes/{id}", s.handleEnvelope)
	mux.HandleFunc("GET /eth/v1/beacon/blobs/{id}", s.handleBlobs)
	mux.HandleFunc("GET /eth/v1/validator/duties/proposer/{epoch}", s.handleProposerDuties)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/committees", s.handleCommittees)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/sync_committees", s.handleSyncCommittees)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/validators", s.handleValidators)
	mux.HandleFunc("POST /eth/v1/beacon/states/{state}/validators", s.handleValidators)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/finality_checkpoints", s.handleFinality)
	mux.HandleFunc("GET /eth/v2/debug/beacon/states/{state}", s.handleState)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/randao", s.handleRandao)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/pending_deposits", s.handlePendingDeposits)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/pending_partial_withdrawals", s.handlePendingPartialWithdrawals)
	mux.HandleFunc("GET /eth/v1/beacon/states/{state}/pending_consolidations", s.handlePendingConsolidations)
	mux.HandleFunc("GET /eth/v1/beacon/rewards/blocks/{id}", s.handleBlockRewards)
	mux.HandleFunc("POST /eth/v1/beacon/rewards/attestations/{epoch}", s.handleAttestationRewards)
	mux.HandleFunc("POST /eth/v1/beacon/rewards/sync_committee/{id}", s.handleSyncCommitteeRewards)

	mux.HandleFunc("GET /mock/info", func(w http.ResponseWriter, _ *http.Request) {
		counts := map[string]int64{}
		s.requests.Range(func(k, v any) bool {
			counts[k.(string)] = v.(*atomic.Int64).Load()

			return true
		})

		out, _ := json.Marshal(map[string]any{
			"genesis_time": genesis.Unix(), "head_slot": c.currentSlot(), "current_epoch": c.currentEpoch(),
			"finalized_epoch": c.finalizedEpoch(), "requests": counts,
		})
		_, _ = w.Write(out)
	})
	mux.HandleFunc("POST /mock/finalized", func(w http.ResponseWriter, r *http.Request) {
		v, err := strconv.ParseInt(r.URL.Query().Get("epoch"), 10, 64)
		if err != nil {
			badRequest(w, "bad epoch")

			return
		}

		c.finalized.Store(v)
		fmt.Fprintf(w, `{"finalized_epoch":%d}`, c.finalizedEpoch())
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		log.Printf("unhandled %s %s", r.Method, r.URL.String())
		notFound(w, "not found")
	})

	log.Printf("listening on %s", *addr)
	log.Fatal(http.ListenAndServe(*addr, mux))
}

func forkSchedule(f forkEpochs) []map[string]string {
	versions := []struct {
		prev, cur string
		epoch     uint64
	}{
		{"0x00000000", "0x00000000", 0},
		{"0x00000000", "0x01000000", f.altair},
		{"0x01000000", "0x02000000", f.altair},
		{"0x02000000", "0x03000000", f.altair},
		{"0x03000000", "0x04000000", f.altair},
		{"0x04000000", "0x05000000", f.electra},
		{"0x05000000", "0x06000000", f.fulu},
		{"0x06000000", "0x07000000", f.gloas},
	}

	out := make([]map[string]string, 0, len(versions))
	for _, v := range versions {
		out = append(out, map[string]string{"previous_version": v.prev, "current_version": v.cur, "epoch": u(v.epoch)})
	}

	return out
}

func specMap(secondsPerSlot uint64, f forkEpochs, chainID uint64) map[string]any {
	return map[string]any{
		"CONFIG_NAME":                                  "xatu-bench",
		"PRESET_BASE":                                  "mainnet",
		"SECONDS_PER_SLOT":                             u(secondsPerSlot),
		"SLOT_DURATION_MS":                             u(secondsPerSlot * 1000),
		"SLOTS_PER_EPOCH":                              u(slotsPerEpoch),
		"EPOCHS_PER_SYNC_COMMITTEE_PERIOD":             u(epochsPerSyncPeriod),
		"SYNC_COMMITTEE_SIZE":                          u(syncCommitteeSize),
		"SYNC_COMMITTEE_SUBNET_COUNT":                  "4",
		"MAX_COMMITTEES_PER_SLOT":                      u(maxCommitteesPerSlot),
		"TARGET_COMMITTEE_SIZE":                        u(targetCommitteeSize),
		"MAX_VALIDATORS_PER_COMMITTEE":                 "2048",
		"SHUFFLE_ROUND_COUNT":                          "90",
		"SLOTS_PER_HISTORICAL_ROOT":                    "8192",
		"EPOCHS_PER_HISTORICAL_VECTOR":                 "65536",
		"EPOCHS_PER_SLASHINGS_VECTOR":                  "8192",
		"HISTORICAL_ROOTS_LIMIT":                       "16777216",
		"VALIDATOR_REGISTRY_LIMIT":                     "1099511627776",
		"MAX_PROPOSER_SLASHINGS":                       "16",
		"MAX_ATTESTER_SLASHINGS":                       "2",
		"MAX_ATTESTATIONS":                             "128",
		"MAX_DEPOSITS":                                 "16",
		"MAX_VOLUNTARY_EXITS":                          "16",
		"MAX_BLS_TO_EXECUTION_CHANGES":                 "16",
		"MAX_WITHDRAWALS_PER_PAYLOAD":                  "16",
		"MAX_BLOB_COMMITMENTS_PER_BLOCK":               "4096",
		"MAX_BLOBS_PER_BLOCK":                          "6",
		"MAX_BLOBS_PER_BLOCK_ELECTRA":                  "9",
		"MAX_ATTESTER_SLASHINGS_ELECTRA":               "1",
		"MAX_ATTESTATIONS_ELECTRA":                     "8",
		"MAX_DEPOSIT_REQUESTS_PER_PAYLOAD":             "8192",
		"MAX_WITHDRAWAL_REQUESTS_PER_PAYLOAD":          "16",
		"MAX_CONSOLIDATION_REQUESTS_PER_PAYLOAD":       "2",
		"KZG_COMMITMENT_INCLUSION_PROOF_DEPTH":         "17",
		"FIELD_ELEMENTS_PER_BLOB":                      "4096",
		"BYTES_PER_LOGS_BLOOM":                         "256",
		"MAX_EXTRA_DATA_BYTES":                         "32",
		"MAX_TRANSACTIONS_PER_PAYLOAD":                 "1048576",
		"MAX_BYTES_PER_TRANSACTION":                    "1073741824",
		"MAX_EFFECTIVE_BALANCE":                        "32000000000",
		"MAX_EFFECTIVE_BALANCE_ELECTRA":                "2048000000000",
		"MIN_DEPOSIT_AMOUNT":                           "1000000000",
		"EFFECTIVE_BALANCE_INCREMENT":                  "1000000000",
		"BASE_REWARD_FACTOR":                           "64",
		"MIN_SYNC_COMMITTEE_PARTICIPANTS":              "1",
		"MIN_GENESIS_ACTIVE_VALIDATOR_COUNT":           "16384",
		"MIN_GENESIS_TIME":                             "1606824000",
		"GENESIS_DELAY":                                "604800",
		"GENESIS_FORK_VERSION":                         "0x00000000",
		"ALTAIR_FORK_VERSION":                          "0x01000000",
		"ALTAIR_FORK_EPOCH":                            u(f.altair),
		"BELLATRIX_FORK_VERSION":                       "0x02000000",
		"BELLATRIX_FORK_EPOCH":                         u(f.altair),
		"CAPELLA_FORK_VERSION":                         "0x03000000",
		"CAPELLA_FORK_EPOCH":                           u(f.altair),
		"DENEB_FORK_VERSION":                           "0x04000000",
		"DENEB_FORK_EPOCH":                             u(f.altair),
		"ELECTRA_FORK_VERSION":                         "0x05000000",
		"ELECTRA_FORK_EPOCH":                           u(f.electra),
		"FULU_FORK_VERSION":                            "0x06000000",
		"FULU_FORK_EPOCH":                              u(f.fulu),
		"GLOAS_FORK_VERSION":                           "0x07000000",
		"GLOAS_FORK_EPOCH":                             u(f.gloas),
		"TERMINAL_TOTAL_DIFFICULTY":                    "0",
		"TERMINAL_BLOCK_HASH":                          "0x0000000000000000000000000000000000000000000000000000000000000000",
		"TERMINAL_BLOCK_HASH_ACTIVATION_EPOCH":         u(farFutureEpoch),
		"SECONDS_PER_ETH1_BLOCK":                       "14",
		"ETH1_FOLLOW_DISTANCE":                         "2048",
		"MIN_VALIDATOR_WITHDRAWABILITY_DELAY":          "256",
		"SHARD_COMMITTEE_PERIOD":                       "256",
		"MIN_EPOCHS_FOR_BLOCK_REQUESTS":                "33024",
		"MIN_EPOCHS_FOR_BLOB_SIDECARS_REQUESTS":        "4096",
		"MIN_EPOCHS_FOR_DATA_COLUMN_SIDECARS_REQUESTS": "4096",
		"DEPOSIT_CHAIN_ID":                             u(chainID),
		"DEPOSIT_NETWORK_ID":                           u(chainID),
		"DEPOSIT_CONTRACT_ADDRESS":                     "0x00000000219ab540356cBB839Cbe05303d7705Fa",
		"INACTIVITY_SCORE_BIAS":                        "4",
		"INACTIVITY_SCORE_RECOVERY_RATE":               "16",
		"EJECTION_BALANCE":                             "16000000000",
		"MIN_PER_EPOCH_CHURN_LIMIT":                    "4",
		"CHURN_LIMIT_QUOTIENT":                         "65536",
		"MAX_PER_EPOCH_ACTIVATION_CHURN_LIMIT":         "8",
		"PROPOSER_SCORE_BOOST":                         "40",
		"MIN_SEED_LOOKAHEAD":                           "1",
		"EPOCHS_PER_ETH1_VOTING_PERIOD":                "64",
		"PTC_SIZE":                                     u(ptcSize),
		"MAX_PAYLOAD_ATTESTATIONS":                     "4",
		"BUILDER_REGISTRY_LIMIT":                       "1099511627776",
		"BUILDER_PENDING_WITHDRAWALS_LIMIT":            "1048576",
		"PROPOSER_REWARD_QUOTIENT":                     "8",
		"WHISTLEBLOWER_REWARD_QUOTIENT":                "512",
		"MIN_EPOCHS_TO_INACTIVITY_PENALTY":             "4",
		"INACTIVITY_PENALTY_QUOTIENT":                  "67108864",
		"BLOB_SCHEDULE":                                []map[string]string{{"EPOCH": u(f.electra), "MAX_BLOBS_PER_BLOCK": "9"}},
	}
}
