#!/usr/bin/env bash
# Compares the peak RSS of the Go and Rust cannons while the beaconValidators deriver writes
# VALIDATORS-validator epochs (default 1,740,000, about Hoodi's count) through a `clickhouse`
# output: each backfills EPOCHS epochs (default 4) from the beacon-chain mock into `default`
# on the compose cluster, with a clickhouse coordinator, RSS sampled every 0.5 s.
# MALLOC_CONF is passed to the Rust binary as _RJEM_MALLOC_CONF when set.
# Usage: validators-memory.sh <go-binary> <rust-binary>
set -uo pipefail
GO="$1"
RUST="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/../.." && pwd)"
OUT="${OUT:-/tmp/bench/parity/validators-memory}"
EPOCHS="${EPOCHS:-4}"
VALIDATORS="${VALIDATORS:-1740000}"
MOCK=127.0.0.1:19332
METRICS=127.0.0.1:19334
FINALIZED=2990
mkdir -p "$OUT" /tmp/bin
ch() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }
(cd "$REPO_ROOT/bench" && go build -o /tmp/bin/beacon-chain-mock ./mocks/beacon-chain)

run() {
  local name=$1 bin=$2 env=$3 dir="$OUT/$1"
  rm -rf "$dir" && mkdir -p "$dir"
  for t in canonical_beacon_validators canonical_beacon_validators_pubkeys canonical_beacon_validators_withdrawal_credentials; do
    ch --query "TRUNCATE TABLE IF EXISTS default.${t}_local ON CLUSTER '{cluster}' SYNC" >/dev/null
  done
  ch --query "DROP DATABASE IF EXISTS vmem_coord_$name"
  ch --query "CREATE DATABASE vmem_coord_$name"
  /tmp/bin/beacon-chain-mock -addr "$MOCK" -seconds-per-slot 12 -head-epoch 3000 -anchor-epoch 2900 \
    -finalized-epoch "$FINALIZED" -validators "$VALIDATORS" -electra-epoch 0 >"$dir/mock.log" 2>&1 &
  local mock=$!
  for _ in $(seq 1 600); do curl -sf -o /dev/null "http://$MOCK/eth/v1/node/version" && break; sleep 0.5; done
  python3 - "$dir/config.yaml" "$name" $((FINALIZED - EPOCHS + 1)) <<'PY'
import sys, yaml
out, name, to = sys.argv[1], sys.argv[2], int(sys.argv[3])
off = ["attesterSlashing", "blsToExecutionChange", "deposit", "executionTransaction", "proposerSlashing",
       "voluntaryExit", "withdrawal", "beaconBlock", "beaconBlobSidecar", "proposerDuty", "elaboratedAttestation",
       "beaconCommittee", "beaconSyncCommittee", "beaconBlockSyncAggregate", "beaconBlockGraffiti",
       "executionRequestDeposit", "executionRequestWithdrawal", "executionRequestConsolidation", "blockReward",
       "attestationReward", "phase0Reward", "syncCommitteeReward", "randao", "finalityCheckpoint",
       "beaconStatePendingDeposit", "beaconStatePendingPartialWithdrawal", "beaconStatePendingConsolidation"]
consensus = {d: {"enabled": False} for d in off}
consensus["beaconValidators"] = {"enabled": True, "iterator": {"backfill": {"enabled": True, "toEpoch": to}}}
yaml.safe_dump({
    "logging": "info", "metricsAddr": "127.0.0.1:19334", "name": "validators-memory", "ntpServer": "time.google.com",
    "coordinator": {"type": "clickhouse", "clickhouse": {"dsn": f"clickhouse://localhost:9000/vmem_coord_{name}"}},
    "ethereum": {"overrideNetworkName": "xatu-bench-cannon", "beacon": {"address": "http://127.0.0.1:19332"}},
    "derivers": {"consensus": consensus},
    "outputs": [{"name": "clickhouse", "type": "clickhouse", "config": {
        "dsn": "clickhouse://localhost:9000/default",
        "chgo": {"maxConns": 4, "queryTimeout": "5m", "readTimeout": "5m"},
        "defaults": {"insertSettings": {"insert_quorum": 0, "insert_distributed_sync": 1}}}}],
}, open(out, "w"))
PY
  local start
  start=$(date +%s)
  env $env "$bin" cannon --config "$dir/config.yaml" >"$dir/cannon.log" 2>&1 &
  local pid=$! peak=0 rss rows=0
  while kill -0 "$pid" 2>/dev/null && [ $(($(date +%s) - start)) -lt 1800 ]; do
    rss=$(awk '/VmRSS/ {print $2}' "/proc/$pid/status" 2>/dev/null)
    echo "$(($(date +%s) - start)) ${rss:-0}" >>"$dir/rss.txt"
    [ "${rss:-0}" -gt "$peak" ] && peak=$rss
    rows=$(curl -s "http://$METRICS/metrics" | awk '/^xatu_cannon_rows_written_total/ {v = $NF + 0; if (n == 0 || v < m) m = v; n++} END {printf "%d", n == 3 ? m : 0}')
    [ "$rows" -ge $((EPOCHS * VALIDATORS)) ] && break
    sleep 0.5
  done
  kill -INT "$pid" 2>/dev/null; wait "$pid"; kill "$mock"; wait "$mock" 2>/dev/null
  echo "{\"impl\": \"$name\", \"peak_rss_mib\": $((peak / 1024)), \"seconds\": $(($(date +%s) - start)), \"rows_per_table\": $rows}"
}

run go "$GO" ""
run rust "$RUST" "${MALLOC_CONF:+_RJEM_MALLOC_CONF=$MALLOC_CONF}"
