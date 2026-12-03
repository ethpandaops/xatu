#!/usr/bin/env bash
set -uo pipefail
source "$(dirname "$0")/env.sh"
BIN=$1 SCENARIO=$2 BASELINE=$3
FAULT_AT=${FAULT_AT:-25}
FAULT_FOR=${FAULT_FOR:-30}
DEADLINE=${DEADLINE:-900}
RUN="$STATE_DIR/run-$(basename "$BIN")-$SCENARIO-$$"
mkdir -p "$RUN"

if [[ ${FAULT_LAYER:-cl} == el ]]; then
  CONFIG=$FAULT_DIR/cannon-el.yaml
  el_up
  el_reset_locations
  export FAULT_CRYO_DIR=$RUN/cryo FAULT_CRYO_BIN=$FAULT_DIR/cryo-fault.sh FAULT_CRYO_MODE_FILE=$RUN/cryo-mode
  echo ok >"$FAULT_CRYO_MODE_FILE"
  done_check() { el_done; }
else
  CONFIG=$FAULT_DIR/cannon.yaml
  up
  [[ ${FAULT_ARCHIVE:-false} == true ]] && archive_up
  if [[ ${FAULT_BACKFILL:-true} == true ]]; then
    set_locations "$FINALIZED_EPOCH" "$FINALIZED_EPOCH"
  else
    set_locations "$TO_EPOCH" "$TO_EPOCH"
  fi
  done_check() { locations_done "$FINALIZED_EPOCH"; }
fi
stop sink
start_sink "$RUN/events.txt"
beacon_fault mode=ok

CANNON_PID=
launch() {
  "$BIN" cannon --config "$CONFIG" >>"$RUN/cannon.log" 2>&1 </dev/null &
  CANNON_PID=$!
  (
    while kill -0 "$CANNON_PID" 2>/dev/null; do
      awk -v t="$(date +%s)" '/VmRSS/ {print t, $2}' "/proc/$CANNON_PID/status" 2>/dev/null >>"$RUN/rss.txt"
      sleep 1
    done
  ) &
}

scrape() {
  curl -sf -m 5 "http://$CANNON_METRICS/metrics" >"$RUN/metrics-$1.txt" || true
}

EXIT_CODE= EXIT_SECONDS=
terminate() {
  local sig=$1 t0 t1
  scrape "before-$sig"
  t0=$(date +%s.%N)
  kill -"$sig" "$CANNON_PID"
  wait "$CANNON_PID"
  EXIT_CODE=$?
  t1=$(date +%s.%N)
  EXIT_SECONDS=$(printf "%.2f" "$(echo "$t1 - $t0" | bc)")
  locations >"$RUN/locations-$sig.txt"
}

total() {
  awk -v re="$2" '$0 ~ re && $1 !~ /^#/ {s += $NF} END {printf "%d", s}' "$RUN/metrics-$1.txt" 2>/dev/null || echo 0
}

t_start=$(date +%s)
launch
sleep "$FAULT_AT"
kill -0 "$CANNON_PID" 2>/dev/null || { echo "{\"error\":\"cannon exited before the fault\"}"; exit 1; }

STOP_CODE=null STOP_SECONDS=null SNAPSHOT=
case $SCENARIO in
  sigterm | sigkill)
    sig=$([[ $SCENARIO == sigterm ]] && echo TERM || echo KILL)
    terminate "$sig"
    STOP_CODE=$EXIT_CODE STOP_SECONDS=$EXIT_SECONDS
    [[ ${FAULT_LAYER:-cl} == el ]] || SNAPSHOT="$RUN/locations-$sig.txt"
    sleep 2
    launch
    ;;
  sigterm-sink-hang)
    kill -STOP "$(cat "$STATE_DIR/sink.pid")"
    sleep 5
    terminate TERM
    STOP_CODE=$EXIT_CODE STOP_SECONDS=$EXIT_SECONDS
    SNAPSHOT="$RUN/locations-TERM.txt"
    kill -CONT "$(cat "$STATE_DIR/sink.pid")"
    sleep 2
    launch
    ;;
  sink-down)
    stop sink KILL
    sleep "$FAULT_FOR"
    start_sink "$RUN/events.txt"
    ;;
  sink-fail)
    sink_mode fail
    sleep "$FAULT_FOR"
    sink_mode ok
    ;;
  sink-slow)
    sink_mode delay "${SINK_DELAY_MS:-2000}"
    sleep "$FAULT_FOR"
    sink_mode ok
    ;;
  sink-hang)
    kill -STOP "$(cat "$STATE_DIR/sink.pid")"
    sleep "$FAULT_FOR"
    kill -CONT "$(cat "$STATE_DIR/sink.pid")"
    ;;
  beacon-5xx | beacon-404 | beacon-404-blocks | beacon-reset | beacon-delay)
    mode=${SCENARIO#beacon-}
    match=${FAULT_MATCH:-.}
    if [[ $mode == 404-blocks ]]; then
      mode=404 match=^/eth/v2/beacon/blocks/
    fi
    beacon_fault "mode=$mode&rate=${FAULT_RATE:-0.3}&ms=${FAULT_MS:-5000}&match=$match"
    sleep "$FAULT_FOR"
    beacon_fault mode=ok
    ;;
  beacon-restart)
    stop beacon-mock KILL
    sleep "$FAULT_FOR"
    start_mock
    ;;
  el-5xx | el-reset | el-delay)
    el_fault "mode=${SCENARIO#el-}&rate=${FAULT_RATE:-0.3}&ms=${FAULT_MS:-5000}"
    sleep "$FAULT_FOR"
    el_fault mode=ok
    ;;
  el-down)
    stop el-mock KILL
    sleep "$FAULT_FOR"
    start_el_mock
    ;;
  cryo-fail | cryo-empty)
    echo "${SCENARIO#cryo-}" >"$FAULT_CRYO_MODE_FILE"
    sleep "$FAULT_FOR"
    echo ok >"$FAULT_CRYO_MODE_FILE"
    ;;
  archive-down)
    stop archive KILL
    sleep "$FAULT_FOR"
    archive_up
    ;;
  coord-down)
    stop coordinator KILL
    sleep "$FAULT_FOR"
    start_coordinator
    ;;
  coord-hang)
    kill -STOP "$(cat "$STATE_DIR/coordinator.pid")"
    sleep "$FAULT_FOR"
    kill -CONT "$(cat "$STATE_DIR/coordinator.pid")"
    ;;
  none) ;;
  *)
    echo "{\"error\":\"unknown scenario $SCENARIO\"}"
    exit 1
    ;;
esac

complete=true
until done_check; do
  if ! kill -0 "$CANNON_PID" 2>/dev/null; then
    complete=false
    break
  fi
  if (($(date +%s) - t_start > DEADLINE)); then
    complete=false
    break
  fi
  sleep 1
done
t_done=$(date +%s)
sleep 5
terminate TERM
END_CODE=$EXIT_CODE END_SECONDS=$EXIT_SECONDS
sleep 2
stop sink

derived=$(total before-TERM '^xatu_cannon_decorated_event_total')
exported=$(total before-TERM 'items_exported_total')
failed=$(total before-TERM 'items_failed_total')
dropped=$(total before-TERM 'items_dropped_total')
[[ -e $BASELINE ]] || cp "$RUN/events.txt" "$BASELINE"
analysis=$(python3 "$FAULT_DIR/analyze.py" "$BASELINE" "$RUN/events.txt" ${SNAPSHOT:+"$SNAPSHOT"})
printf '{"bin":"%s","scenario":"%s","complete":%s,"run_seconds":%d,"fault_stop_exit":%s,"fault_stop_seconds":%s,"end_exit":%s,"end_shutdown_seconds":%s,"peak_rss_mb":%d,"metrics_last_process":{"decorated":%s,"exported":%s,"failed":%s,"dropped":%s},"sink":%s,"dir":"%s"}\n' \
  "$(basename "$BIN")" "$SCENARIO" "$complete" $((t_done - t_start)) "$STOP_CODE" "$STOP_SECONDS" \
  "$END_CODE" "$END_SECONDS" "$(awk '$2 > m {m = $2} END {print int(m / 1024)}' "$RUN/rss.txt")" "$derived" "$exported" "$failed" "$dropped" "$analysis" "$RUN" | tee -a "${RESULTS:-/tmp/faults/cannon/results.jsonl}"
