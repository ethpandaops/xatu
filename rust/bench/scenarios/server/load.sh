#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/common.sh"
SECONDS_ARG="${1:-30}"
RATE_ARG="${2:-}"

if [ "$LOAD_MIX" = production ]; then
  MIX_ARGS=(-corpus "$CORPUS" -batch "${LOAD_BATCH:-116}" -payloads 128)
else
  MIX_ARGS=(-batch "${LOAD_BATCH:-300}")
fi

lost() {
  curl -sf "$METRICS_URL" | awk '/^xatu_processor_items_(dropped|failed)_total/ {s += $NF} END {printf "%d", s}'
}

if [ -z "$RATE_ARG" ]; then
  exec "$LOAD_BIN" -addr "$GRPC_ADDR" -duration "${SECONDS_ARG}s" -warmup 3s \
    -concurrency "${LOAD_CONCURRENCY:-64}" -conns "${LOAD_CONNS:-8}" "${MIX_ARGS[@]}" \
    -user bench -pass bench-password
fi

before=$(lost)
out=$("$LOAD_BIN" -addr "$GRPC_ADDR" -duration "${SECONDS_ARG}s" -warmup 3s -rate "$RATE_ARG" ${LOAD_PROGRESS:+-progress 250ms} \
  -conns "${LOAD_CONNS:-8}" "${MIX_ARGS[@]}" -user bench -pass bench-password)
after=$(lost)
python3 -c 'import json, sys; r = json.loads(sys.argv[1]); r["xatu_dropped"] = int(sys.argv[3]) - int(sys.argv[2]); print(json.dumps(r))' \
  "$out" "$before" "$after"
