#!/usr/bin/env bash
# usage: outage.sh <go|rust> <kafka|http|xatu> [sinks]
# Offers CreateEvents load and takes one destination away for OUTAGE seconds mid-run: the Kafka broker is stopped
# (OUTAGE_MODE=stop) or frozen (OUTAGE_MODE=pause), the HTTP sink stops listening, or the downstream Go server
# behind the xatu output is stopped (stop) or frozen (pause) and restarted. Counts loss, duplicates,
# caller errors, peak RSS and recovery against what the server acknowledged. With TERM_DURING_OUTAGE=1 the server
# gets SIGTERM halfway through the outage instead, and the result reports how long it took to exit.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
TARGET="$2"
SINKS="${3:-$TARGET}"
LOAD_SECONDS="${LOAD_SECONDS:-60}"
OUTAGE_AFTER="${OUTAGE_AFTER:-10}"
OUTAGE="${OUTAGE:-30}"
OUTAGE_MODE="${OUTAGE_MODE:-stop}"

RUN="outage-$TARGET-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
mkdir -p "$DIR"
build_tool
[[ "$SINKS" == *kafka* ]] && { ensure_kafka; "$TOOL" kafka-topic -brokers "$BROKERS" -topic "fault-$RUN" >/dev/null; }
[[ "$SINKS" == *http* || "$SINKS" == *xatu* ]] && start_sink
[[ "$SINKS" == *xatu* ]] && { start_downstream "$DIR" || exit 1; }

write_config "$DIR/config.yaml" "$SINKS" "fault-$RUN"
start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
start_load "$DIR" "$RUN" "$LOAD_SECONDS"
sleep "$OUTAGE_AFTER"
DOWN_MS=$(now_ms)
case "$TARGET" in
  kafka) docker "$OUTAGE_MODE" xatu-kafka >/dev/null ;;
  http) sink_mode "down=1" ;;
  xatu) if [ "$OUTAGE_MODE" = pause ]; then kill -STOP "$DOWNSTREAM_PID"; else stop_downstream TERM; fi ;;
esac
TERM_RESULT=""
if [ "${TERM_DURING_OUTAGE:-0}" = 1 ]; then
  sleep $((OUTAGE / 2))
  cp "$DIR/metrics.last" "$DIR/metrics.total"
  stop_server TERM
  stop_watch
  touch "$DIR/stop-load"
  TERM_RESULT="\"term_exit_code\": $EXIT_CODE, \"term_shutdown_s\": $STOP_SECONDS, "
  sleep $((OUTAGE - OUTAGE / 2))
else
  sleep "$OUTAGE"
fi
UP_MS=$(now_ms)
case "$TARGET" in
  kafka)
    if [ "$OUTAGE_MODE" = pause ]; then docker unpause xatu-kafka >/dev/null; else ensure_kafka; fi
    ;;
  http) sink_mode "down=0" ;;
  xatu) if [ "$OUTAGE_MODE" = pause ]; then kill -CONT "$DOWNSTREAM_PID"; else start_downstream "$DIR"; fi ;;
esac
wait "$LOAD_PID"
sleep "${SETTLE:-5}"
if [ -z "$TERM_RESULT" ]; then
  cp "$DIR/metrics.last" "$DIR/metrics.total"
  stop_server TERM
  stop_watch
fi

[[ "$SINKS" == *xatu* ]] && { sleep 2; stop_downstream TERM; }
for s in ${SINKS//,/ }; do collect_sink "$DIR" "$s" "$RUN" "fault-$RUN"; done
RECOVERY=$(awk -v t="$UP_MS" '$3 == "ok" && $4 >= t {print $5 - t; exit}' <(sort -k4,4n "$DIR/requests.log"))
DURING=$(awk -v a="$DOWN_MS" -v b="$UP_MS" '$3 == "ok" && $5 > a && $4 < b {s += $2} END {print s + 0}' "$DIR/requests.log")
result_json "$DIR" "outage-$TARGET-$OUTAGE_MODE" "$IMPL" "$SINKS" \
  "{$TERM_RESULT\"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS, \"acked_during_outage\": $DURING, \"first_ok_after_recovery_ms\": ${RECOVERY:-null}, \"dir\": \"$DIR\"}"
