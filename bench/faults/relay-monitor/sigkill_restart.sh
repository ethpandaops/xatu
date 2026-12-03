#!/usr/bin/env bash
DELAY_MS=${3:-0}
DOWN_SECS=${DOWN_SECS:-5}
export WORKERS=${WORKERS:-1} SINK_KIND=recsink
source "$(dirname "$0")/lib.sh"
start_env
[ "$DELAY_MS" -gt 0 ] && sink_mode "{\"mode\":\"ok\",\"delay_ms\":$DELAY_MS}"
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${RUN1:-15}"
python3 -c 'import time; time.sleep((0.1 + 0.9 * (time.time_ns() % 1000003) / 1000003))'
scrape final-1
T_KILL=$(now_ms)
stop_rm KILL
KILL_EXIT=$EXIT_CODE
locations >"$RUN_DIR/locations-kill.txt"
sleep "$DOWN_SECS"
T_RESTART=$(now_ms)
start_rm || { echo '{"error":"restart failed"}'; exit 1; }
sleep "${RUN2:-15}"
sink_mode '{"mode":"ok","delay_ms":0}'
quiesce
scrape final-2
locations >"$RUN_DIR/locations-end.txt"
stop_rm TERM
mock_mode "fail_pct=100"
curl -fsS "$MOCK/mock/served" >"$RUN_DIR/served.tsv"
curl -fsS "$SINK_CTL/dump" >"$RUN_DIR/sinkdump.tsv"
mock_stats final
sink_stats final
report --variant "sink-delay-${DELAY_MS}ms-workers-$WORKERS-down-${DOWN_SECS}s" --detail --signal-ms "$T_KILL" --restart-ms "$T_RESTART" \
  --locations "$RUN_DIR/locations-kill.txt" --extra kill_exit_code=$KILL_EXIT
