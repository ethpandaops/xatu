#!/usr/bin/env bash
# usage: sigkill.sh <go|rust> [sinks]
# Offers CreateEvents load, SIGKILLs the server mid-run (as after an OOM kill), restarts it after RESTART_AFTER
# seconds while the load keeps going, then counts what each sink received against what the server acknowledged.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
SINKS="${2:-kafka}"
LOAD_SECONDS="${LOAD_SECONDS:-20}"
KILL_AFTER="${KILL_AFTER:-8}"
RESTART_AFTER="${RESTART_AFTER:-2}"

RUN="sigkill-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
mkdir -p "$DIR"
build_tool
[[ "$SINKS" == *kafka* ]] && { ensure_kafka; "$TOOL" kafka-topic -brokers "$BROKERS" -topic "fault-$RUN" >/dev/null; }
[[ "$SINKS" == *http* ]] && { start_sink; [ -n "${SINK_DELAY:-}" ] && sink_mode "delay=$SINK_DELAY"; }

write_config "$DIR/config.yaml" "$SINKS" "fault-$RUN"
start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
start_load "$DIR" "$RUN" "$LOAD_SECONDS"
sleep "$KILL_AFTER"
stop_server KILL
KILL_EXIT=$EXIT_CODE
cp "$DIR/metrics.last" "$DIR/metrics.first"
sleep "$RESTART_AFTER"
start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
echo "$SERVER_PID" >"$DIR/server.pid"
wait "$LOAD_PID"
sleep 1
stop_server TERM
stop_watch
add_metrics "$(cat "$DIR/metrics.first")" "$(cat "$DIR/metrics.last")" >"$DIR/metrics.total"

for s in ${SINKS//,/ }; do collect_sink "$DIR" "$s" "$RUN" "fault-$RUN"; done
result_json "$DIR" sigkill "$IMPL" "$SINKS" "{\"kill_exit_code\": $KILL_EXIT, \"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS, \"dir\": \"$DIR\"}"
