#!/usr/bin/env bash
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
IMPLS=${IMPLS:-go rust}
RUNS=${RUNS:-3}
RELAYS=${RELAYS:-4}
OUT=${OUT:-$HERE/results/$(date +%Y%m%d-%H%M%S).jsonl}
ONLY=${ONLY:-}
mkdir -p "$(dirname "$OUT")"
CASES=(
  "relay_errors.sh 5xx 50"
  "relay_errors.sh timeout 50"
  "relay_errors.sh truncate 50"
  "relay_errors.sh malformed 50"
  "relay_errors.sh reset 50"
  "relay_errors.sh stall 50"
  "relay_isolation.sh timeout 0"
  "relay_isolation.sh timeout 0,1,2"
  "relay_isolation.sh stall 0"
  "sink_outage.sh down 30"
  "sink_outage.sh hang 30"
  "slow_sink.sh 1000"
  "sigterm.sh 0 0"
  "sigterm.sh 1000 200"
  "sigterm_stuck_sink.sh hang"
  "sigterm_stuck_sink.sh down"
  "sigterm_hung_relays.sh timeout"
  "sigkill_restart.sh 2000"
  "duplicates.sh all"
)
for c in "${CASES[@]}"; do
  set -- $c
  script=$1
  shift
  [ -n "$ONLY" ] && ! grep -qE "$ONLY" <<<"$c" && continue
  for run in $(seq 1 "$RUNS"); do
    for impl in $IMPLS; do
      line=$("$HERE/$script" "$impl" "$RELAYS" "$@" 2>/dev/null | tail -1)
      [ -n "$line" ] || line="{\"scenario\":\"${script%.sh}\",\"impl\":\"$impl\",\"args\":\"$*\",\"error\":\"no result\"}"
      echo "$line" | tee -a "$OUT"
    done
  done
done
