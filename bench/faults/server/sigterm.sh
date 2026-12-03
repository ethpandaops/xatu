#!/usr/bin/env bash
# usage: sigterm.sh <go|rust> [sinks]
# Offers CreateEvents load, sends SIGTERM mid-run while the load keeps going (as in a rollout), and counts what each
# sink received against what the server acknowledged. FREEZE_CLIENT=1 freezes the load generator (SIGSTOP) just
# before the SIGTERM, so its connections and requests stay open without reading responses, and resumes it once the
# server has exited.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
SINKS="${2:-kafka}"
LOAD_SECONDS="${LOAD_SECONDS:-20}"
TERM_AFTER="${TERM_AFTER:-8}"

RUN="sigterm-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
mkdir -p "$DIR"
build_tool
[[ "$SINKS" == *kafka* ]] && { ensure_kafka; "$TOOL" kafka-topic -brokers "$BROKERS" -topic "fault-$RUN" >/dev/null; }
[[ "$SINKS" == *http* ]] && { start_sink; [ -n "${SINK_DELAY:-}" ] && sink_mode "delay=$SINK_DELAY"; }

write_config "$DIR/config.yaml" "$SINKS" "fault-$RUN"
start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
start_load "$DIR" "$RUN" "$LOAD_SECONDS"
sleep "$TERM_AFTER"
[ "${FREEZE_CLIENT:-0}" = 1 ] && kill -STOP "$LOAD_PID"
TERM_MS=$(now_ms)
stop_server TERM
stop_watch
[ "${FREEZE_CLIENT:-0}" = 1 ] && kill -CONT "$LOAD_PID"
wait "$LOAD_PID"

for s in ${SINKS//,/ }; do collect_sink "$DIR" "$s" "$RUN" "fault-$RUN"; done
result_json "$DIR" sigterm "$IMPL" "$SINKS" "{\"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS, \"acked_after_term\": $(acked_after "$DIR" "$TERM_MS"), \"dir\": \"$DIR\"}"
