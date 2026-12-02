BENCH_DIR=/tmp/bench/mimicry
REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
MOCK_CONTROL=127.0.0.1:18546
SINK_ADDR=127.0.0.1:18590
METRICS_ADDR=127.0.0.1:19190
POOL_CACHE=/tmp/bench/mimicry
MOCK_PEERS=4
MOCK_PORT=30401
MOCK_OVERLAP=2
DEFAULT_RATE=max
SCENARIO_NOTE=""
POOL_TXS=${MIMICRY_POOL_TXS:-600000}
POOL_BLOBS=${MIMICRY_POOL_BLOBS:-600}
IDLE_TPS=${MIMICRY_IDLE_TPS:-40}

alive() {
  [ -f "$1" ] && kill -0 "$(cat "$1")" 2>/dev/null
}

mock_stat() {
  curl -sf "$MOCK_CONTROL/stats" | python3 -c "import json,sys; print(json.load(sys.stdin)[\"$1\"])"
}
