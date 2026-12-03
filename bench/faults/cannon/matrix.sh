#!/usr/bin/env bash
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
BASELINE=$1 REPS=$2
shift 2
for rep in $(seq 1 "$REPS"); do
  for scenario in "$@"; do
    FAULT_SLOT=${GO_SLOT:-0} "$HERE/scenario.sh" "${GO_BIN:-/tmp/bin/xatu-go}" "$scenario" "$BASELINE" >/dev/null &
    FAULT_SLOT=${RUST_SLOT:-1} "$HERE/scenario.sh" "${RUST_BIN:-/tmp/bin/xatu-rust}" "$scenario" "$BASELINE" >/dev/null &
    wait
  done
done
