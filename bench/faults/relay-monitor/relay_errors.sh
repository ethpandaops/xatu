#!/usr/bin/env bash
MODE=${3:-5xx}
PCT=${4:-50}
FAULT_SECS=${FAULT_SECS:-20}
source "$(dirname "$0")/lib.sh"
case $MODE in
  5xx) KNOB=fail_pct ;;
  timeout) KNOB=timeout_pct ;;
  truncate) KNOB=truncate_pct ;;
  malformed) KNOB=malformed_pct ;;
  reset) KNOB=reset_pct ;;
  stall) KNOB=stall_pct ;;
  *) echo "unknown mode $MODE" >&2; exit 2 ;;
esac
start_env
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${WARMUP:-5}"
mock_mode "$KNOB=$PCT&fault_relays=${FAULT_RELAYS:-}"
sleep "$FAULT_SECS"
mock_mode "$KNOB=0"
sleep "${RECOVER:-5}"
quiesce
scrape final
mock_stats final
sink_stats final
alive && stop_rm TERM
report --variant "$MODE-$PCT%${FAULT_RELAYS:+-relays-$FAULT_RELAYS}"
