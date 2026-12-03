#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
mkdir -p "$RUN_DIR"

[[ -x "$BIN_DIR/xatu-go" ]] || (cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/xatu-go" github.com/ethpandaops/xatu)
[[ -x "$BIN_DIR/bench-sink" ]] || (cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/bench-sink" "./tools/sink")
(cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/discv-net" "./mocks/discv-net")

wait_port() {
  for _ in $(seq 1 100); do
    (exec 3<>"/dev/tcp/${1%:*}/${1#*:}") 2>/dev/null && return 0
    sleep 0.1
  done
  echo "timeout waiting for $1" >&2
  return 1
}

wait_log() {
  for _ in $(seq 1 "$3"); do
    grep -q "$2" "$1" && return 0
    sleep 1
  done
  echo "timeout waiting for '$2' in $1" >&2
  tail -5 "$1" >&2
  return 1
}

stop_pid "$RUN_DIR/net-a.pid"
stop_pid "$RUN_DIR/net-b.pid"

psql_q < "$SCENARIO_DIR/reset.sql"

if ! pid_alive "$RUN_DIR/coordinator.pid"; then
  "$BIN_DIR/xatu-go" server --config "$SCENARIO_DIR/coordinator.yaml" > "$RUN_DIR/coordinator.log" 2>&1 &
  echo $! > "$RUN_DIR/coordinator.pid"
fi
wait_port "$COORDINATOR_ADDR"

if ! pid_alive "$RUN_DIR/sink.pid"; then
  "$BIN_DIR/bench-sink" -addr "$SINK_ADDR" > "$RUN_DIR/sink.log" 2>&1 &
  echo $! > "$RUN_DIR/sink.pid"
fi
wait_port "$SINK_ADDR"
curl -sf -XPOST "http://$SINK_ADDR/reset" > /dev/null

GOGC=50 "$BIN_DIR/discv-net" "${NET_A_ARGS[@]}" > "$RUN_DIR/net-a.log" 2>&1 &
echo $! > "$RUN_DIR/net-a.pid"
GOGC=50 "$BIN_DIR/discv-net" "${NET_B_ARGS[@]}" > "$RUN_DIR/net-b.log" 2>&1 &
echo $! > "$RUN_DIR/net-b.pid"

wait_log "$RUN_DIR/net-a.log" "nodes up" 300
wait_log "$RUN_DIR/net-b.log" "nodes up" 600
sleep 10
echo "discovery scenario up: net A $NET_A_NODES nodes, net B $NET_B_NODES nodes, coordinator $COORDINATOR_ADDR"
