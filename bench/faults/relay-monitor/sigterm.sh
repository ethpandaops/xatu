#!/usr/bin/env bash
DELAY_MS=${3:-0}
LATENCY_MS=${4:-0}
export SINK_KIND=recsink
source "$(dirname "$0")/lib.sh"
start_env
mock_mode "latency_ms=$LATENCY_MS"
start_rm || { echo '{"error":"startup failed"}'; exit 1; }
sleep "${WARMUP:-10}"
[ "$DELAY_MS" -gt 0 ] && sink_mode "{\"mode\":\"ok\",\"delay_ms\":$DELAY_MS}"
sleep "${LOADED:-2}"
python3 -c 'import time; time.sleep((0.1 + 0.9 * (time.time_ns() % 1000003) / 1000003))'
scrape final
T_SIGNAL=$(now_ms)
stop_rm TERM
sleep 2
mock_mode "fail_pct=100"
curl -fsS "$MOCK/mock/served" >"$RUN_DIR/served.tsv"
curl -fsS "$SINK_CTL/dump" >"$RUN_DIR/sinkdump.tsv"
mock_stats final
sink_stats final
report --variant "sink-delay-${DELAY_MS}ms-relay-latency-${LATENCY_MS}ms" --detail --signal-ms "$T_SIGNAL"
