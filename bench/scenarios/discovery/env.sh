#!/usr/bin/env bash
SCENARIO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCENARIO_DIR/../../../.." && pwd)"
RUN_DIR=/tmp/bench/discovery
BIN_DIR=/tmp/bin

COORDINATOR_ADDR=127.0.0.1:27180
SINK_ADDR=127.0.0.1:27154
METRICS_ADDR=127.0.0.1:27191
NET_A_CONTROL=127.0.0.1:27153
NET_B_CONTROL=127.0.0.1:27155
BEACON_ADDR=127.0.0.1:27152

NET_A_NODES=${NET_A_NODES:-300}
NET_A_ARGS=(-n "$NET_A_NODES" -seed 1 -ip-prefix 127.77 -rlpx 30 -libp2p 30 -beacon "$BEACON_ADDR" -control "$NET_A_CONTROL" -start-batch 100000)
NET_B_NODES=${NET_B_NODES:-1000}
NET_B_ARGS=(-n "$NET_B_NODES" -seed 2 -ip-prefix 127.78 -rlpx 100 -libp2p 40 -beacon "" -control "$NET_B_CONTROL" -start-batch 100000)
CHURN_RATE=${CHURN_RATE:-10}
BRIDGE_SETTLE=${BRIDGE_SETTLE:-20}
FIND_GRACE=${FIND_GRACE:-30}

psql_q() {
  docker exec -i xatu-postgres psql -U user -d xatu -tA -q "$@"
}

pid_alive() {
  [[ -f "$1" ]] && kill -0 "$(cat "$1")" 2>/dev/null
}

stop_pid() {
  local f=$1
  if pid_alive "$f"; then
    local p
    p=$(cat "$f")
    kill "$p" 2>/dev/null || true
    for _ in $(seq 1 50); do kill -0 "$p" 2>/dev/null || break; sleep 0.1; done
    kill -9 "$p" 2>/dev/null || true
  fi
  rm -f "$f"
}
