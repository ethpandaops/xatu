#!/usr/bin/env bash
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
RUNS="${RUNS:-3}"
GO_BIN="${GO_BIN:-/tmp/bin/xatu-go}"
RS_BIN="${RS_BIN:-/tmp/bin/xatu-rust}"
OUT="${OUT:-/tmp/bench/faults/consumoor}"
RESULTS="${RESULTS:-$OUT/results.jsonl}"
SCENARIOS=("$@")
if [ ${#SCENARIOS[@]} -eq 0 ]; then
  mapfile -t SCENARIOS < <(python3 -c "import sys; sys.path.insert(0, '$HERE'); import run; print('\n'.join(run.SCENARIOS))")
fi
mkdir -p "$OUT"
for i in $(seq 1 "$RUNS"); do
  for s in "${SCENARIOS[@]}"; do
    for bin in "$GO_BIN" "$RS_BIN"; do
      python3 "$HERE/run.py" "$s" "$bin" --out "$OUT" >>"$RESULTS" 2>>"$OUT/sweep.err" || echo "{\"scenario\": \"$s\", \"binary\": \"$bin\", \"error\": true}" >>"$RESULTS"
    done
  done
done
