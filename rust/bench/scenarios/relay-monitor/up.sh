#!/usr/bin/env bash
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../../../.." && pwd)
D=/tmp/bench/relay-monitor
mkdir -p "$D" /tmp/bin

[ -x /tmp/bin/mev-relay-mock ] || (cd "$REPO/rust/bench" && go build -o /tmp/bin/mev-relay-mock "./mocks/mev-relay")
[ -x /tmp/bin/bench-sink ] || (cd "$REPO/rust/bench" && go build -o /tmp/bin/bench-sink "./tools/sink")

start() {
  local name=$1
  shift
  if [ -f "$D/$name.pid" ] && kill -0 "$(cat "$D/$name.pid")" 2>/dev/null; then
    return
  fi
  nohup "$@" >"$D/$name.log" 2>&1 &
  echo $! >"$D/$name.pid"
}

wait_http() {
  for _ in $(seq 1 200); do
    curl -fsS -o /dev/null "$1" 2>/dev/null && return 0
    sleep 0.1
  done
  echo "timed out waiting for $1" >&2
  return 1
}

wait_tcp() {
  for _ in $(seq 1 200); do
    (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null && return 0
    sleep 0.1
  done
  echo "timed out waiting for port $1" >&2
  return 1
}

start mock /tmp/bin/mev-relay-mock -seconds-per-slot 1 -bids 100 -relays 26101,26102,26103,26104,26105,26106,26107 -beacon-port 26110 ${MOCK_ARGS:-}
start sink /tmp/bin/bench-sink -addr 127.0.0.1:26130
start coordinator /tmp/bin/xatu-go server --config "$HERE/coordinator.yaml"

wait_http http://127.0.0.1:26110/mock/stats
wait_http http://127.0.0.1:26130/stats
wait_tcp 26120

docker exec xatu-postgres psql -q -U user -d xatu \
  -c "DELETE FROM relay_monitor_location WHERE meta_client_name = 'xatu-bench-relay-monitor'" >/dev/null

curl -fsS -X POST "http://127.0.0.1:26110/mock/mode?bids=100&load=0" >/dev/null
curl -fsS -X POST http://127.0.0.1:26110/mock/reset >/dev/null
curl -fsS -X POST http://127.0.0.1:26130/reset >/dev/null
