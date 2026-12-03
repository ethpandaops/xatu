# cannon fault scenarios

Cannon derives events per epoch (consensus) or block range (execution) and only then moves its location in the coordinator. These scripts check that a location never moves past events the sink has not accepted, and count exactly which events go missing or are sent twice when cannon, its sink, the beacon node, the execution node, cryo or the coordinator fail.

## Setup

- `env.sh` starts, per slot (`FAULT_SLOT`, ports `19230 + 20 * slot`), a beacon chain mock (`bench/mocks/beacon-chain`, 12 s slots, 2000 validators, Electra from epoch 90, finality frozen at epoch 110, genesis fixed in `/tmp/faults/cannon/genesis` so every mock serves the same chain), `faultproxy` in front of it, the Go server as coordinator with its own Postgres database (`xatu_faults<slot>`) and `capsink`. Execution scenarios (`FAULT_LAYER=el`) add `bench/mocks/el-rpc-chain` (1500 blocks below the CL-finalized ceiling) behind a second `faultproxy`, and run cryo through `cryo-fault.sh`. `FAULT_MOCK_ARGS` adds flags to the mock, such as `-fulu-epoch 95 -gloas-epoch 100 -duplicate-blob-commitments` for Gloas blocks that commit to a blob twice, whose `/eth/v1/beacon/blobs` returns it once as Teku does. `FAULT_ARCHIVE=true` enables cannon's `ethereum.blockArchive`: `tools/eraarchive` writes era files (and Gloas envelope sidecars) of the mock's blocks up to the head epoch and serves them with Range support on port `19238 + 20 * slot`. Events must not change with the archive; `xatu_cannon_ethereum_block_archive_*` in `metrics-before-TERM.txt` shows what it served.
- `cannon.yaml` enables the 27 consensus derivers of the equivalence check, backfilling from epoch 110 to `FAULT_TO_EPOCH` (80), or following head from `FAULT_TO_EPOCH` to 110 with `FAULT_BACKFILL=false`. `cannon-el.yaml` enables the 16 execution derivers, backfilling from the ceiling down 1500 blocks.
- `capsink` is an HTTP output sink that records one line per event: name, epoch, slot and a hash of the event without its id, time and client id. Validators events and execution rows are recorded per validator and per row, since their chunking is not stable. `POST /__mode?m=ok|fail|delay|hang&ms=N` makes it answer 503 or wait.
- `faultproxy` forwards to a mock. `POST /__fault?mode=5xx|404|reset|delay&rate=0.3&ms=5000&match=REGEX` fails that share of matching requests.

## Scripts

- `scenario.sh BIN SCENARIO BASELINE` starts BIN from a fresh location, injects the fault `FAULT_AT` seconds in for `FAULT_FOR` seconds, runs until every deriver reaches its target (restarting cannon after `sigterm`/`sigkill`), stops cannon with SIGTERM and prints `{"complete", "fault_stop_exit", "fault_stop_seconds", "end_shutdown_seconds", "metrics_last_process", "sink": {...}}`. `sink` comes from `analyze.py`: `expected` and `delivered` events, `missing` and `duplicated` events and the (event, slot) pairs they belong to, and `ahead_of_sink`, the events of epochs the coordinator already had checkpointed at the moment cannon was stopped that the sink had not received. When BASELINE does not exist yet, the run's events become the baseline, so `scenario.sh BIN none BASELINE` records one; Go and Rust record identical baselines.
- `matrix.sh BASELINE REPS SCENARIO...` runs every scenario against Go (`GO_SLOT`, default 0) and Rust (`RUST_SLOT`, default 1) side by side, appending to `/tmp/faults/cannon/results.jsonl` (`RESULTS`).

Scenarios: `sigterm`, `sigkill`, `sigterm-sink-hang` (SIGTERM while the sink is frozen), `sink-down` (sink killed), `sink-fail` (503), `sink-slow` (2 s per request), `sink-hang` (sink frozen with SIGSTOP), `beacon-5xx`, `beacon-404` (any endpoint), `beacon-404-blocks` (block endpoint only, as for a missed slot), `beacon-reset`, `beacon-delay`, `beacon-restart` (mock killed and restarted), `coord-down` (server killed and restarted), `coord-hang` (server frozen with SIGSTOP); with `FAULT_ARCHIVE=true` also `archive-down` (era archive killed and restarted); with `FAULT_LAYER=el` also `el-5xx`, `el-reset`, `el-down`, `cryo-fail` (cryo exits 1) and `cryo-empty` (cryo exits 0 without output).

```sh
./scenario.sh /tmp/bin/xatu-go none /tmp/faults/cannon/base.txt
./matrix.sh /tmp/faults/cannon/base.txt 3 sigkill sigterm sink-down coord-down
FAULT_BACKFILL=false FAULT_TO_EPOCH=90 ./scenario.sh /tmp/bin/xatu-go none /tmp/faults/cannon/base-head.txt
FAULT_LAYER=el ./scenario.sh /tmp/bin/xatu-go none /tmp/faults/cannon/base-el.txt
FAULT_MOCK_ARGS="-fulu-epoch 95 -gloas-epoch 100 -duplicate-blob-commitments" ./scenario.sh /tmp/bin/xatu-go none /tmp/faults/cannon/base-dup.txt
FAULT_ARCHIVE=true ./scenario.sh /tmp/bin/xatu-rust none /tmp/faults/cannon/base.txt
FAULT_ARCHIVE=true ./scenario.sh /tmp/bin/xatu-rust archive-down /tmp/faults/cannon/base.txt
FAULT_LAYER=el ./scenario.sh /tmp/bin/xatu-rust el-5xx /tmp/faults/cannon/base-el.txt
```
