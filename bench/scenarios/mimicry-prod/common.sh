BENCH_DIR=/tmp/bench/mimicry-prod
REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
MOCK_CONTROL=127.0.0.1:18548
SINK_ADDR=127.0.0.1:18592
METRICS_ADDR=127.0.0.1:19192
POOL_CACHE=/tmp/bench/mimicry
MOCK_PEERS=150
MOCK_PORT=31401
MOCK_OVERLAP=60
DEFAULT_RATE=${MIMICRY_PROD_RATE:-120}
SCENARIO_NOTE=". Production-shaped: 150 peers (production instances hold 137-153) with blob announcements on. Each transaction is announced by 60 of them and 1 in 37 is a blob transaction, so blob announcement events are about 62% of output, as on mainnet. Idle runs at ${MIMICRY_PROD_IDLE_TPS:-4} unique tx/s (about 240 announcements/s, production p50 233/s); load runs at the production peak, 120 unique tx/s (7,200 announcements/s against 7,127/s)"
POOL_TXS=${MIMICRY_PROD_POOL_TXS:-170000}
POOL_BLOBS=${MIMICRY_PROD_POOL_BLOBS:-4700}
IDLE_TPS=${MIMICRY_PROD_IDLE_TPS:-4}

alive() {
  [ -f "$1" ] && kill -0 "$(cat "$1")" 2>/dev/null
}

mock_stat() {
  curl -sf "$MOCK_CONTROL/stats" | python3 -c "import json,sys; print(json.load(sys.stdin)[\"$1\"])"
}
