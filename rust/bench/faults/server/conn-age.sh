#!/usr/bin/env bash
# usage: conn-age.sh <go|rust> [sinks]
# keepAlive.maxConnectionAge under load: connections are recycled every MAX_CONNECTION_AGE while requests are in
# flight (each held SINK_DELAY by a slow HTTP sink, longer than MAX_CONNECTION_AGE_GRACE when set so). Counts
# requests cut off by the recycle and whether their events were delivered anyway.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
SINKS="${2:-http}"
LOAD_SECONDS="${LOAD_SECONDS:-20}"
export MAX_CONNECTION_AGE="${MAX_CONNECTION_AGE:-3s}"
export MAX_CONNECTION_AGE_GRACE="${MAX_CONNECTION_AGE_GRACE:-1s}"

RUN="conn-age-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
mkdir -p "$DIR"
build_tool
[[ "$SINKS" == *kafka* ]] && { ensure_kafka; "$TOOL" kafka-topic -brokers "$BROKERS" -topic "fault-$RUN" >/dev/null; }
[[ "$SINKS" == *http* ]] && { start_sink; sink_mode "delay=${SINK_DELAY:-1500ms}"; }

write_config "$DIR/config.yaml" "$SINKS" "fault-$RUN"
start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
start_load "$DIR" "$RUN" "$LOAD_SECONDS"
wait "$LOAD_PID"
sleep "${SETTLE:-3}"
cp "$DIR/metrics.last" "$DIR/metrics.total"
stop_server TERM
stop_watch

for s in ${SINKS//,/ }; do collect_sink "$DIR" "$s" "$RUN" "fault-$RUN"; done
result_json "$DIR" conn-age "$IMPL" "$SINKS" "{\"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS, \"dir\": \"$DIR\"}"
