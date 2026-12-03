#!/usr/bin/env bash
# usage: slow.sh <go|rust> [sinks]
# Offers more CreateEvents load than a slow HTTP sink (SINK_DELAY per request) can take, with a small output queue
# (HTTP_MAX_QUEUE), and checks that every event the server did not deliver was refused to the caller and counted in
# xatu_processor_items_dropped_total or _failed_total.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
SINKS="${2:-http}"
LOAD_SECONDS="${LOAD_SECONDS:-20}"
export HTTP_MAX_QUEUE="${HTTP_MAX_QUEUE:-2000}"
export HTTP_WORKERS="${HTTP_WORKERS:-2}"
export HTTP_BATCH="${HTTP_BATCH:-500}"

RUN="slow-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
mkdir -p "$DIR"
build_tool
[[ "$SINKS" == *kafka* ]] && { ensure_kafka; "$TOOL" kafka-topic -brokers "$BROKERS" -topic "fault-$RUN" >/dev/null; }
start_sink
sink_mode "delay=${SINK_DELAY:-1s}"

write_config "$DIR/config.yaml" "$SINKS" "fault-$RUN"
start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
start_load "$DIR" "$RUN" "$LOAD_SECONDS"
wait "$LOAD_PID"
sleep "${SETTLE:-5}"
cp "$DIR/metrics.last" "$DIR/metrics.total"
stop_server TERM
stop_watch

for s in ${SINKS//,/ }; do collect_sink "$DIR" "$s" "$RUN" "fault-$RUN"; done
result_json "$DIR" "slow-${SHIPPING:-sync}" "$IMPL" "$SINKS" "{\"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS, \"dir\": \"$DIR\"}"
