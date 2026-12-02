#!/usr/bin/env bash
MODE=${3:-down}
OUTAGE_SECS=${4:-30}
source "$(dirname "$0")/lib.sh"
start_env
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${WARMUP:-5}"
scrape before
sink_mode "{\"mode\":\"$MODE\",\"status\":503}"
PEAK_RSS=0
QUEUED_MAX=0
for _ in $(seq 1 "$OUTAGE_SECS"); do
  sleep 1
  rss=$(awk '/VmRSS/ {print $2 * 1024}' /proc/$RM_PID/status 2>/dev/null || echo 0)
  [ "${rss:-0}" -gt "$PEAK_RSS" ] && PEAK_RSS=$rss
  q=$(curl -fsS --max-time 2 "$METRICS" 2>/dev/null | awk '/^xatu_processor_items_queued/ {print int($2)}' | head -1)
  [ "${q:-0}" -gt "$QUEUED_MAX" ] && QUEUED_MAX=${q:-0}
done
scrape outage
sink_mode '{"mode":"ok"}'
T_RECOVER=$(now_ms)
sleep "${RECOVER:-10}"
quiesce
scrape final
mock_stats final
sink_stats final
alive && stop_rm TERM
report --variant "$MODE-${OUTAGE_SECS}s" --extra peak_rss_bytes=$PEAK_RSS max_items_queued=$QUEUED_MAX
