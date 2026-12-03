#!/usr/bin/env bash
MODE=${3:-timeout}
BAD=${4:-0}
FAULT_SECS=${FAULT_SECS:-20}
export SINK_KIND=recsink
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
mock_mode "$KNOB=100&fault_relays=$BAD"
sleep "$FAULT_SECS"
mock_mode "$KNOB=0&fault_relays="
sleep "${RECOVER:-15}"
quiesce
scrape final
mock_stats final
sink_stats final
alive && stop_rm TERM
curl -fsS "$MOCK/mock/served" >"$RUN_DIR/served.tsv"
curl -fsS "$SINK_CTL/dump" >"$RUN_DIR/sinkdump.tsv"
report --variant "$MODE-100%-bad-relays-$BAD" --detail
