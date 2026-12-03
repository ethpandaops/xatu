#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/common.sh"
mkdir -p "$BENCH_DIR"

if [ ! -x /tmp/bin/el-peer-mock ] || [ -n "$(find "$REPO_ROOT/rust/bench/mocks/el-peer" -newer /tmp/bin/el-peer-mock -name '*.go')" ]; then
  (cd "$REPO_ROOT/rust/bench" && go build -o /tmp/bin/el-peer-mock "./mocks/el-peer")
fi
if [ ! -x /tmp/bin/bench-sink ]; then
  (cd "$REPO_ROOT/rust/bench" && go build -o /tmp/bin/bench-sink "./tools/sink")
fi

if ! alive "$BENCH_DIR/sink.pid"; then
  setsid /tmp/bin/bench-sink -addr "$SINK_ADDR" > "$BENCH_DIR/sink.log" 2>&1 < /dev/null &
  echo $! > "$BENCH_DIR/sink.pid"
fi

if ! alive "$BENCH_DIR/mock.pid"; then
  setsid /tmp/bin/el-peer-mock -peers "$MOCK_PEERS" -port "$MOCK_PORT" -overlap "$MOCK_OVERLAP" -control "$MOCK_CONTROL" \
    -txs "$POOL_TXS" -blobs "$POOL_BLOBS" -cache "$POOL_CACHE" -rate 0 \
    > "$BENCH_DIR/mock.log" 2>&1 < /dev/null &
  echo $! > "$BENCH_DIR/mock.pid"
fi

for _ in $(seq 1 1800); do
  if curl -sf "$MOCK_CONTROL/stats" > /dev/null && curl -sf "$SINK_ADDR/stats" > /dev/null; then
    curl -sf -XPOST "$MOCK_CONTROL/rate?tps=0" > /dev/null
    curl -sf -XPOST "$SINK_ADDR/reset" > /dev/null
    exit 0
  fi
  alive "$BENCH_DIR/mock.pid" || { tail -20 "$BENCH_DIR/mock.log" >&2; exit 1; }
  sleep 0.5
done
echo "mocks did not start" >&2
exit 1
