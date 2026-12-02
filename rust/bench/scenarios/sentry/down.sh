#!/usr/bin/env bash
set -uo pipefail
source "$(dirname "$0")/env.sh"

for name in mock sink; do
	if alive "$BENCH_DIR/$name.pid"; then
		kill "$(cat "$BENCH_DIR/$name.pid")" 2>/dev/null
	fi
	rm -f "$BENCH_DIR/$name.pid"
done
