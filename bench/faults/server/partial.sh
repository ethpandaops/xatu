#!/usr/bin/env bash
# usage: partial.sh <go|rust> [sinks]
# Request completeness with several sync sinks: the HTTP sink answers FAIL_STATUS for FAIL_SECONDS mid-run while
# the other sinks stay healthy. Every request that touched a failing sink must return an error, and no request may
# be acknowledged unless every sink received all of its events.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
SINKS="${2:-kafka,http}"
LOAD_SECONDS="${LOAD_SECONDS:-20}"
FAIL_AFTER="${FAIL_AFTER:-6}"
FAIL_SECONDS="${FAIL_SECONDS:-6}"

RUN="partial-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
mkdir -p "$DIR"
build_tool
[[ "$SINKS" == *kafka* ]] && { ensure_kafka; "$TOOL" kafka-topic -brokers "$BROKERS" -topic "fault-$RUN" >/dev/null; }
start_sink

write_config "$DIR/config.yaml" "$SINKS" "fault-$RUN"
start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
start_load "$DIR" "$RUN" "$LOAD_SECONDS"
sleep "$FAIL_AFTER"
sink_mode "status=${FAIL_STATUS:-500}"
sleep "$FAIL_SECONDS"
sink_mode "status=200"
wait "$LOAD_PID"
sleep 2
cp "$DIR/metrics.last" "$DIR/metrics.total"
stop_server TERM
stop_watch

for s in ${SINKS//,/ }; do collect_sink "$DIR" "$s" "$RUN" "fault-$RUN"; done
result_json "$DIR" partial "$IMPL" "$SINKS" "{\"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS, \"dir\": \"$DIR\"}"
