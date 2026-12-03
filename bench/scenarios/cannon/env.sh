#!/usr/bin/env bash
SCENARIO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCENARIO_DIR/../../../.." && pwd)"
STATE_DIR=/tmp/bench/cannon
BIN_DIR=/tmp/bin
MOCK_ADDR=127.0.0.1:19132
SINK_ADDR=127.0.0.1:19133
COORDINATOR_METRICS=127.0.0.1:19131
CANNON_METRICS=127.0.0.1:19134
NETWORK_ID=7011893082
HEAD_EPOCH=${CANNON_BENCH_HEAD_EPOCH:-2600}
FINALIZED_EPOCH=$((HEAD_EPOCH - 10))
ANCHOR_EPOCH=${CANNON_BENCH_ANCHOR_EPOCH:-1000}
TO_EPOCH=1000
FOLLOW_HEAD=${CANNON_BENCH_FOLLOW_HEAD:-false}
ALL_DERIVERS=${CANNON_BENCH_ALL_DERIVERS:-false}
FOLLOW_START_EPOCH=$((ANCHOR_EPOCH + 1))
PSQL=(docker exec -i xatu-postgres psql -q -v ON_ERROR_STOP=1 -U user -d xatu)
CANNON_TYPES=(
  BEACON_API_ETH_V2_BEACON_BLOCK_ATTESTER_SLASHING
  BEACON_API_ETH_V2_BEACON_BLOCK_PROPOSER_SLASHING
  BEACON_API_ETH_V2_BEACON_BLOCK_VOLUNTARY_EXIT
  BEACON_API_ETH_V2_BEACON_BLOCK_DEPOSIT
  BEACON_API_ETH_V2_BEACON_BLOCK_BLS_TO_EXECUTION_CHANGE
  BEACON_API_ETH_V2_BEACON_BLOCK_EXECUTION_TRANSACTION
  BEACON_API_ETH_V2_BEACON_BLOCK_WITHDRAWAL
  BEACON_API_ETH_V2_BEACON_BLOCK
  BEACON_API_ETH_V1_BEACON_BLOB_SIDECAR
  BEACON_API_ETH_V1_PROPOSER_DUTY
  BEACON_API_ETH_V2_BEACON_BLOCK_ELABORATED_ATTESTATION
  BEACON_API_ETH_V1_BEACON_COMMITTEE
  BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE
  BEACON_API_ETH_V2_BEACON_BLOCK_SYNC_AGGREGATE
  BEACON_API_ETH_V2_BEACON_BLOCK_GRAFFITI
  BEACON_API_ETH_V1_BEACON_BLOCK_REWARD
  BEACON_API_ETH_V1_BEACON_SYNC_COMMITTEE_REWARD
  BEACON_API_ETH_V1_BEACON_STATE_RANDAO
  BEACON_API_ETH_V1_BEACON_STATE_FINALITY_CHECKPOINT
)
if [[ $ALL_DERIVERS == true ]]; then
  CANNON_TYPES+=(BEACON_API_ETH_V1_BEACON_VALIDATORS BEACON_API_ETH_V1_BEACON_ATTESTATION_REWARD)
fi

set_locations() {
  local finalized=$1 backfill=$2 sql="DELETE FROM cannon_location WHERE network_id = '$NETWORK_ID';"
  for t in "${CANNON_TYPES[@]}"; do
    sql+="INSERT INTO cannon_location (network_id, type, value) VALUES ('$NETWORK_ID', '$t', '{\"backfillingCheckpointMarker\":{\"finalizedEpoch\":\"$finalized\",\"backfillEpoch\":\"$backfill\"}}');"
  done
  echo "$sql" | "${PSQL[@]}"
}

blocks_fetched() {
  curl -sf "http://$CANNON_METRICS/metrics" | awk '/^xatu_cannon_ethereum_blocks_fetched_total/ {s += $NF} END {printf "%d", s}'
}

min_finalized_location() {
  "${PSQL[@]}" -At -c "SELECT min((value::json->'backfillingCheckpointMarker'->>'finalizedEpoch')::bigint) FROM cannon_location WHERE network_id = '$NETWORK_ID';"
}

start() {
  local name=$1; shift
  local pidfile="$STATE_DIR/$name.pid"
  if [[ -f $pidfile ]] && kill -0 "$(cat "$pidfile")" 2>/dev/null; then
    return 0
  fi
  setsid nohup "$@" >"$STATE_DIR/$name.log" 2>&1 < /dev/null &
  echo $! >"$pidfile"
}

wait_http() {
  local url=$1 timeout=${2:-180}
  for _ in $(seq 1 $((timeout * 5))); do
    curl -sf -o /dev/null "$url" && return 0
    sleep 0.2
  done
  echo "timed out waiting for $url" >&2
  return 1
}
