#!/usr/bin/env bash
source "$(dirname "$0")/env.sh"
for name in beacon-mock bench-sink coordinator; do
  pidfile="$STATE_DIR/$name.pid"
  if [[ -f $pidfile ]]; then
    kill "$(cat "$pidfile")" 2>/dev/null || true
    rm -f "$pidfile"
  fi
done
"${PSQL[@]}" -c "DELETE FROM cannon_location WHERE network_id = '$NETWORK_ID';" >/dev/null 2>&1 || true
