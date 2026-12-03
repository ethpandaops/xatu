#!/usr/bin/env bash
set -uo pipefail
source "$(dirname "$0")/common.sh"
if [ "${BENCH_CLEAN:-0}" = 1 ]; then
  [ -x "$LOAD_BIN" ] && "$LOAD_BIN" -delete-topics "$TOPICS"
  rm -rf "$BENCH_DIR"
fi
exit 0
