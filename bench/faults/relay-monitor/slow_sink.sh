#!/usr/bin/env bash
DELAY_MS=${3:-1000}
SLOW_SECS=${SLOW_SECS:-20}
export QUEUE=${QUEUE:-2000} BATCH=${BATCH:-500} WORKERS=${WORKERS:-1}
source "$(dirname "$0")/lib.sh"
start_env
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${WARMUP:-5}"
sink_mode "{\"mode\":\"ok\",\"delay_ms\":$DELAY_MS}"
sleep "$SLOW_SECS"
scrape slow
sink_mode '{"mode":"ok","delay_ms":0}'
sleep "${RECOVER:-5}"
quiesce
scrape final
mock_stats final
sink_stats final
alive && stop_rm TERM
report --variant "delay-${DELAY_MS}ms-queue-$QUEUE-batch-$BATCH-workers-$WORKERS"
