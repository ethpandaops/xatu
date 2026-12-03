#!/usr/bin/env bash
FAULT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT=${REPO_ROOT:-"$(cd "$FAULT_DIR/../../.." && pwd)"}
BIN_DIR=${BIN_DIR:-/tmp/bin}
SLOT=${FAULT_SLOT:-0}
STATE_DIR=${STATE_DIR:-/tmp/faults/cannon/slot$SLOT}
BASE_PORT=$((19230 + SLOT * 20))
NETWORK_ID=7011893085
export FAULT_DB=xatu_faults$SLOT
export FAULT_COORD_PORT=$BASE_PORT
export FAULT_COORD_METRICS_PORT=$((BASE_PORT + 1))
export FAULT_MOCK_PORT=$((BASE_PORT + 2))
export FAULT_PROXY_PORT=$((BASE_PORT + 3))
export FAULT_CANNON_METRICS_PORT=$((BASE_PORT + 4))
export FAULT_SINK_PORT=$((BASE_PORT + 5))
export FAULT_EL_MOCK_PORT=$((BASE_PORT + 6))
export FAULT_EL_PROXY_PORT=$((BASE_PORT + 7))
export FAULT_ARCHIVE_PORT=$((BASE_PORT + 8))
MOCK_ADDR=127.0.0.1:$FAULT_MOCK_PORT
PROXY_ADDR=127.0.0.1:$FAULT_PROXY_PORT
CANNON_METRICS=127.0.0.1:$FAULT_CANNON_METRICS_PORT
SINK_PORT=$FAULT_SINK_PORT
COORD_METRICS=127.0.0.1:$FAULT_COORD_METRICS_PORT
HEAD_EPOCH=${FAULT_HEAD_EPOCH:-112}
FINALIZED_EPOCH=${FAULT_FINALIZED_EPOCH:-110}
TO_EPOCH=${FAULT_TO_EPOCH:-80}
SECONDS_PER_SLOT=${FAULT_SECONDS_PER_SLOT:-12}
PSQL=(docker exec -i xatu-postgres psql -q -v ON_ERROR_STOP=1 -U user -d "$FAULT_DB")
GENESIS_FILE=$(dirname "$STATE_DIR")/genesis
mkdir -p "$STATE_DIR"
[[ -s $GENESIS_FILE ]] || echo $(($(date +%s) - HEAD_EPOCH * 32 * SECONDS_PER_SLOT)) >"$GENESIS_FILE"
GENESIS_TIME=$(cat "$GENESIS_FILE")

start() {
  local name=$1; shift
  setsid "$@" >>"$STATE_DIR/$name.log" 2>&1 </dev/null &
  echo $! >"$STATE_DIR/$name.pid"
}

stop() {
  local pidfile="$STATE_DIR/$1.pid" sig=${2:-TERM}
  [[ -f $pidfile ]] || return 0
  kill -"$sig" "$(cat "$pidfile")" 2>/dev/null || true
  rm -f "$pidfile"
}

wait_http() {
  local url=$1 timeout=${2:-120}
  for _ in $(seq 1 $((timeout * 5))); do
    curl -sf -o /dev/null "$url" && return 0
    sleep 0.2
  done
  echo "timed out waiting for $url" >&2
  return 1
}

start_mock() {
  start beacon-mock "$BIN_DIR/beacon-chain-mock" -addr "$MOCK_ADDR" -seconds-per-slot "$SECONDS_PER_SLOT" \
    -genesis-time "$GENESIS_TIME" -anchor-epoch 0 -finalized-epoch "$FINALIZED_EPOCH" -electra-epoch 90 \
    -validators 2000 -chain-id "$NETWORK_ID" ${FAULT_MOCK_ARGS:-}
  wait_http "http://$MOCK_ADDR/eth/v1/node/version" 300
}

start_coordinator() {
  start coordinator "$BIN_DIR/xatu-go" server --config "$FAULT_DIR/coordinator.yaml"
  wait_http "http://$COORD_METRICS/metrics" 60
}

start_sink() {
  start sink "$BIN_DIR/capsink" -addr "127.0.0.1:$SINK_PORT" -out "$1"
  wait_http "http://127.0.0.1:$SINK_PORT/__mode" 30
}

sink_mode() {
  curl -sf -X POST "http://127.0.0.1:$SINK_PORT/__mode?m=$1&ms=${2:-0}" >/dev/null
}

beacon_fault() {
  curl -sf -X POST "http://$PROXY_ADDR/__fault?$1" >/dev/null
}

deriver_types() {
  cut -d' ' -f1 "$FAULT_DIR/types.txt"
}

set_locations() {
  local finalized=$1 backfill=$2 sql="DELETE FROM cannon_location WHERE network_id = '$NETWORK_ID';"
  for t in $(deriver_types); do
    sql+="INSERT INTO cannon_location (network_id, type, value) VALUES ('$NETWORK_ID', '$t', '{\"backfillingCheckpointMarker\":{\"finalizedEpoch\":\"$finalized\",\"backfillEpoch\":\"$backfill\"}}');"
  done
  echo "$sql" | "${PSQL[@]}"
}

locations() {
  "${PSQL[@]}" -At -F' ' -c "SELECT type, COALESCE(value::json->'backfillingCheckpointMarker'->>'finalizedEpoch', '0'), COALESCE(value::json->'backfillingCheckpointMarker'->>'backfillEpoch', '0') FROM cannon_location WHERE network_id = '$NETWORK_ID' ORDER BY type"
}

locations_done() {
  local finalized=$1 n
  n=$(locations | awk -v f="$finalized" -v t="$TO_EPOCH" '
    NR == FNR { fork[$1] = $2; next }
    { target = fork[$1] > t ? fork[$1] : t }
    $2 == f && $3 <= target' "$FAULT_DIR/types.txt" - | wc -l)
  [[ $n -ge $(deriver_types | wc -l) ]]
}

create_db() {
  docker exec -i xatu-postgres psql -q -U user -d xatu -At -c "SELECT 1 FROM pg_database WHERE datname = '$FAULT_DB'" | grep -q 1 && return 0
  docker exec -i xatu-postgres psql -q -U user -d xatu -c "CREATE DATABASE $FAULT_DB"
  for f in $(ls "$REPO_ROOT"/migrations/postgres/*up.sql | sort); do "${PSQL[@]}" <"$f" >/dev/null; done
}

up() {
  create_db
  [[ -x $BIN_DIR/capsink ]] || (cd "$REPO_ROOT/bench" && go build -o "$BIN_DIR/capsink" "./faults/cannon/capsink")
  [[ -x $BIN_DIR/faultproxy ]] || (cd "$REPO_ROOT/bench" && go build -o "$BIN_DIR/faultproxy" "./faults/cannon/faultproxy")
  [[ -x $BIN_DIR/beacon-chain-mock ]] || (cd "$REPO_ROOT/bench" && go build -o "$BIN_DIR/beacon-chain-mock" "./mocks/beacon-chain")
  curl -sf -o /dev/null "http://$MOCK_ADDR/eth/v1/node/version" || start_mock
  curl -sf -o /dev/null "http://$PROXY_ADDR/__fault" || start proxy "$BIN_DIR/faultproxy" -addr "$PROXY_ADDR" -upstream "http://$MOCK_ADDR"
  curl -sf -o /dev/null "http://$COORD_METRICS/metrics" || start_coordinator
  wait_http "http://$PROXY_ADDR/__fault" 30
  beacon_fault mode=ok
}

archive_up() {
  [[ -x $BIN_DIR/eraarchive ]] || (cd "$REPO_ROOT/bench" && go build -o "$BIN_DIR/eraarchive" "./tools/eraarchive")
  curl -sf -o /dev/null "http://127.0.0.1:$FAULT_ARCHIVE_PORT/" && return 0
  rm -rf "$STATE_DIR/era"
  start archive "$BIN_DIR/eraarchive" -beacon "http://$MOCK_ADDR" -network xatu-faults-cannon \
    -to-slot $((HEAD_EPOCH * 32 - 1)) -dir "$STATE_DIR/era" -serve "127.0.0.1:$FAULT_ARCHIVE_PORT"
  wait_http "http://127.0.0.1:$FAULT_ARCHIVE_PORT/" 600
}

down() {
  for name in cannon sink archive el-proxy el-mock proxy beacon-mock coordinator; do stop "$name"; done
}

EL_TYPES=(BLOCK TRANSACTION LOGS TRACES NATIVE_TRANSFERS ERC20_TRANSFERS ERC721_TRANSFERS CONTRACTS BALANCE_DIFFS
  STORAGE_DIFFS NONCE_DIFFS BALANCE_READS STORAGE_READS NONCE_READS FOUR_BYTE_COUNTS ADDRESS_APPEARANCES)

el_ceiling() {
  local root slot
  root=$(curl -sf "http://$MOCK_ADDR/eth/v1/beacon/states/head/finality_checkpoints" | jq -r .data.finalized.root)
  slot=$(curl -sf "http://$MOCK_ADDR/eth/v1/beacon/headers/$root" | jq -r .data.header.message.slot)
  echo $((10000000 + slot))
}

start_el_mock() {
  local ceiling
  ceiling=$(el_ceiling)
  start el-mock "$BIN_DIR/el-rpc-chain" -addr "127.0.0.1:$FAULT_EL_MOCK_PORT" -chain-id "$NETWORK_ID" \
    -from $((ceiling - ${FAULT_EL_BLOCKS:-1500} - 20)) -to $((ceiling + 20)) -txs "${FAULT_EL_TXS:-20}"
  wait_http "http://127.0.0.1:$FAULT_EL_MOCK_PORT/" 120
}

el_up() {
  up
  [[ -x $BIN_DIR/el-rpc-chain ]] || (cd "$REPO_ROOT/bench" && go build -o "$BIN_DIR/el-rpc-chain" "./mocks/el-rpc-chain")
  curl -sf -o /dev/null "http://127.0.0.1:$FAULT_EL_MOCK_PORT/" || start_el_mock
  curl -sf -o /dev/null "http://127.0.0.1:$FAULT_EL_PROXY_PORT/__fault" ||
    start el-proxy "$BIN_DIR/faultproxy" -addr "127.0.0.1:$FAULT_EL_PROXY_PORT" -upstream "http://127.0.0.1:$FAULT_EL_MOCK_PORT"
  wait_http "http://127.0.0.1:$FAULT_EL_PROXY_PORT/__fault" 30
  curl -sf -X POST "http://127.0.0.1:$FAULT_EL_PROXY_PORT/__fault?mode=ok" >/dev/null
  FAULT_EL_CEILING=$(el_ceiling)
  export FAULT_TO_BLOCK=$((FAULT_EL_CEILING - ${FAULT_EL_BLOCKS:-1500}))
}

el_fault() {
  curl -sf -X POST "http://127.0.0.1:$FAULT_EL_PROXY_PORT/__fault?$1" >/dev/null
}

el_reset_locations() {
  echo "DELETE FROM cannon_location WHERE network_id = '$NETWORK_ID' AND type LIKE 'EXECUTION_CANONICAL_%';" | "${PSQL[@]}"
}

el_done() {
  local n
  n=$("${PSQL[@]}" -At -F' ' -c "SELECT type, COALESCE(value::json->'backfillingBlockMarker'->>'finalizedBlock', '0'), COALESCE(value::json->'backfillingBlockMarker'->>'backfillBlock', '0') FROM cannon_location WHERE network_id = '$NETWORK_ID' AND type LIKE 'EXECUTION_CANONICAL_%'" |
    awk -v c="$FAULT_EL_CEILING" -v to="$FAULT_TO_BLOCK" '$2 == c && $3 == to {n++} END {print n + 0}')
  [[ $n -ge ${#EL_TYPES[@]} ]]
}
