#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"

if [ ! -x "$MOCK_BIN" ]; then
	(cd "$REPO_ROOT/rust/bench" && go build -o "$MOCK_BIN" "./mocks/beacon-sse")
fi
if [ ! -x "$SINK_BIN" ]; then
	(cd "$REPO_ROOT/rust/bench" && go build -o "$SINK_BIN" "./tools/sink")
fi

if ! alive "$BENCH_DIR/mock.pid"; then
	"$MOCK_BIN" -addr "$MOCK_ADDR" >"$BENCH_DIR/mock.log" 2>&1 &
	echo $! >"$BENCH_DIR/mock.pid"
fi
if ! alive "$BENCH_DIR/sink.pid"; then
	"$SINK_BIN" -addr "$SINK_ADDR" >"$BENCH_DIR/sink.log" 2>&1 &
	echo $! >"$BENCH_DIR/sink.pid"
fi

for _ in $(seq 1 100); do
	if curl -sf "http://$MOCK_ADDR/control" >/dev/null && curl -sf "http://$SINK_ADDR/stats" >/dev/null; then
		break
	fi
	sleep 0.1
done

set_rates "$IDLE_RATES"
curl -sf -X POST "http://$SINK_ADDR/reset" >/dev/null
