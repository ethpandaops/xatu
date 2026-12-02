#!/usr/bin/env bash
MODE=${3:-timeout}
export SINK_KIND=recsink
source "$(dirname "$0")/lib.sh"
case $MODE in
  timeout) KNOB=timeout_pct ;;
  stall) KNOB=stall_pct ;;
  *) echo "unknown mode $MODE" >&2; exit 2 ;;
esac
start_env
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${WARMUP:-5}"
mock_mode "$KNOB=100"
sleep "${HUNG_SECS:-3}"
scrape final
T_SIGNAL=$(now_ms)
stop_rm TERM
mock_mode "$KNOB=0&fail_pct=100"
sleep 1
curl -fsS "$MOCK/mock/served" >"$RUN_DIR/served.tsv"
curl -fsS "$SINK_CTL/dump" >"$RUN_DIR/sinkdump.tsv"
mock_stats final
sink_stats final
report --variant "relays-$MODE-100%" --detail --signal-ms "$T_SIGNAL"
