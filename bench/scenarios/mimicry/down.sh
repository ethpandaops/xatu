#!/usr/bin/env bash
source "$(dirname "$0")/common.sh"
for name in mock sink; do
  pidfile="$BENCH_DIR/$name.pid"
  if alive "$pidfile"; then
    pid=$(cat "$pidfile")
    kill "$pid" 2>/dev/null
    for _ in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    kill -9 "$pid" 2>/dev/null || true
  fi
  rm -f "$pidfile"
done
exit 0
