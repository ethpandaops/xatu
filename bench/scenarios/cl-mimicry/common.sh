#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO="$(cd "$HERE/../../../.." && pwd)"
STATE=/tmp/bench/cl-mimicry
SINK_ADDR=127.0.0.1:19197
INPUT_ADDR=127.0.0.1:19196
METRICS_URL=http://127.0.0.1:19195/metrics
CORPUS_SLOTS="${CORPUS_SLOTS:-8}"
CORPUS_MODE="${CORPUS_MODE:-production}"
mkdir -p "$STATE"

stop_pid() {
  local file="$STATE/$1.pid"
  if [[ -f "$file" ]]; then
    local pid
    pid="$(cat "$file")"
    if kill -0 "$pid" 2>/dev/null; then
      kill "$pid" 2>/dev/null || true
      for _ in $(seq 50); do kill -0 "$pid" 2>/dev/null || break; sleep 0.1; done
      kill -9 "$pid" 2>/dev/null || true
    fi
    rm -f "$file"
  fi
}

running() {
  local file="$STATE/$1.pid"
  [[ -f "$file" ]] && kill -0 "$(cat "$file")" 2>/dev/null
}
