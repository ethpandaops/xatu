#!/usr/bin/env bash
MODE=${3:-hang}
source "$(dirname "$0")/lib.sh"
start_env
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${WARMUP:-5}"
sink_mode "{\"mode\":\"$MODE\",\"status\":503}"
sleep "${STUCK_SECS:-5}"
scrape final
stop_rm TERM
sink_mode '{"mode":"ok"}'
sleep 2
mock_mode "fail_pct=100"
mock_stats final
sink_stats final
report --variant "sink-$MODE"
