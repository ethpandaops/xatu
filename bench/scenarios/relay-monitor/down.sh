#!/usr/bin/env bash
set -uo pipefail
D=/tmp/bench/relay-monitor
for name in coordinator sink mock; do
  pidf="$D/$name.pid"
  [ -f "$pidf" ] || continue
  pid=$(cat "$pidf")
  if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null
    for _ in $(seq 1 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
    kill -9 "$pid" 2>/dev/null
  fi
  rm -f "$pidf"
done
exit 0
