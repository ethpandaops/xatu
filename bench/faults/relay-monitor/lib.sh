#!/usr/bin/env bash
set -uo pipefail

HERE=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
REPO=$(cd "$HERE/../../../.." && pwd)
WORK=${WORK:-/tmp/faults/relay-monitor}
BIN_GO=${BIN_GO:-/tmp/bin/xatu-go}
BIN_RUST=${BIN_RUST:-/tmp/bin/xatu-rust-rm}
MOCK_BIN=${MOCK_BIN:-/tmp/bin/mev-relay-mock-rm}
IDSINK_BIN=${IDSINK_BIN:-/tmp/bin/idsink}
LOAD=${LOAD:-100}

BEACON_PORT=26180
RELAY_PORTS=(26181 26182 26183 26184 26185 26186 26187)
SINK_PORT=26188
SINK_CTL_PORT=26189
METRICS_PORT=26190
COORD_PORT=26192
COORD_METRICS_PORT=26193
MOCK=http://127.0.0.1:$BEACON_PORT
SINK_CTL=http://127.0.0.1:$SINK_CTL_PORT
METRICS=http://127.0.0.1:$METRICS_PORT/metrics
PUBKEYS=(
  0xac6e77dfe25ecd6110b8e780608cce0dab71fdd5ebea22a16c0205200f2f8e2e3ad3b71d3499c54ad14d6c21b41a37ae
  0xa15b52576bcbf1072f4a011c0f99f9fb6c66f3e1ff321f11f461d15e31b1cb359caa092c71bbded0bae5b5ea401aab7e
  0xa7ab7a996c8584251c8f925da3170bdfd6ebc75d50f5ddc4050a6fdc77f2a3b5fce2cc750d0865e05d7228af97d69561
  0x8b5d2e73e2a3a55c6c87b8b6eb92e0149a125c852751db1422fa951e42a09b82c142c3ea98d0d9930b056a3bc9896b8f
  0xb3ee7afcf27f1f1259ac1787876318c6584ee353097a50ed84f51a1f21a323b3736f271a895c7ce918c038e4265918be
  0x98650451ba02064f7b000f5768cf0cf4d4e492317d82871bdc87ef841a0743f69f0f1eea11168503240ac35d101c9135
  0xa1559ace749633b997cb3fdacffb890aeebdb0f5a3b6aaa7eeeaf1a38af0a8fe88b9e4b1f61f236d2e64d95733327a62
)
NAMES=(relay-a relay-b relay-c relay-d relay-e relay-f relay-g)

IMPL=${1:?usage: $0 go|rust [relays]}
RELAYS=${2:-4}
case $IMPL in
  go) BIN=$BIN_GO ;;
  rust) BIN=$BIN_RUST ;;
  *) echo "impl must be go or rust" >&2; exit 2 ;;
esac
SCENARIO=$(basename "$0" .sh)
RUN_ID=$SCENARIO-$IMPL-$(date +%s%N | cut -c1-13)
RUN_DIR=$WORK/$RUN_ID
RM_NAME=fault-rm-$RUN_ID
mkdir -p "$RUN_DIR"

PIDS=()
RM_PID=
cleanup() {
  [ -n "$RM_PID" ] && kill -9 "$RM_PID" 2>/dev/null
  for p in "${PIDS[@]}"; do kill "$p" 2>/dev/null; done
  sleep 0.3
  for p in "${PIDS[@]}"; do kill -9 "$p" 2>/dev/null; done
  docker exec xatu-postgres psql -q -U user -d xatu \
    -c "DELETE FROM relay_monitor_location WHERE meta_client_name = '$RM_NAME'" >/dev/null 2>&1
}
trap cleanup EXIT

now_ms() { date +%s%3N; }

wait_http() {
  for _ in $(seq 1 300); do
    curl -fsS -o /dev/null "$1" 2>/dev/null && return 0
    sleep 0.1
  done
  echo "timed out waiting for $1" >&2
  return 1
}

wait_tcp() {
  for _ in $(seq 1 300); do
    (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null && return 0
    sleep 0.1
  done
  echo "timed out waiting for port $1" >&2
  return 1
}

write_config() {
  local queue=${QUEUE:-400000} batch=${BATCH:-2000} workers=${WORKERS:-4} export_timeout=${EXPORT_TIMEOUT:-30s}
  local sink_url=${SINK_URL:-http://127.0.0.1:$SINK_PORT/events}
  {
    echo "logging: ${RM_LOG:-info}"
    echo "metricsAddr: \"127.0.0.1:$METRICS_PORT\""
    echo "name: $RM_NAME"
    echo "ntpServer: ${NTP_SERVER:-time.google.com}"
    echo "labels:"
    echo "  bench: faults"
    echo "ethereum:"
    echo "  network: mainnet"
    echo "  beaconNodeUrl: http://127.0.0.1:$BEACON_PORT"
    echo "relays:"
    for i in $(seq 0 $((RELAYS - 1))); do
      echo "  - name: ${NAMES[$i]}"
      echo "    url: http://${PUBKEYS[$i]}@127.0.0.1:${RELAY_PORTS[$i]}"
    done
    echo "schedule:"
    echo "  atSlotTimes: [\"250ms\", \"500ms\", \"750ms\", \"1s\"]"
    echo "coordinator:"
    echo "  address: 127.0.0.1:$COORD_PORT"
    echo "  tls: false"
    echo "consistency:"
    echo "  checkEveryDuration: ${CHECK_EVERY:-200ms}"
    echo "  rateLimitPerRelay: ${RATE_LIMIT:-5}"
    echo "  batchSize: 200"
    echo "  backfill:"
    echo "    enabled: false"
    echo "  forwardFill:"
    echo "    enabled: ${FORWARD_FILL:-true}"
    echo "    trailDistance: 4"
    echo "outputs:"
    echo "  - name: faults"
    echo "    type: http"
    echo "    config:"
    echo "      address: $sink_url"
    echo "      maxQueueSize: $queue"
    echo "      batchTimeout: 100ms"
    echo "      exportTimeout: $export_timeout"
    echo "      maxExportBatchSize: $batch"
    echo "      workers: $workers"
  } >"$RUN_DIR/config.yaml"
  sed -e "s/127.0.0.1:26120/127.0.0.1:$COORD_PORT/" -e "s/127.0.0.1:26121/127.0.0.1:$COORD_METRICS_PORT/" \
    "$REPO/rust/bench/scenarios/relay-monitor/coordinator.yaml" >"$RUN_DIR/coordinator.yaml"
}

relay_ports_csv() {
  local IFS=,
  echo "${RELAY_PORTS[*]:0:$RELAYS}"
}

start_env() {
  write_config
  "$MOCK_BIN" -seconds-per-slot 1 -bids 100 -relays "$(relay_ports_csv)" -beacon-port $BEACON_PORT \
    >"$RUN_DIR/mock.log" 2>&1 &
  PIDS+=($!)
  if [ "${SINK_KIND:-idsink}" = idsink ]; then
    "$IDSINK_BIN" -addr 127.0.0.1:$SINK_PORT -control 127.0.0.1:$SINK_CTL_PORT >"$RUN_DIR/sink.log" 2>&1 &
  else
    python3 "$HERE/recsink.py" $SINK_PORT $SINK_CTL_PORT >"$RUN_DIR/sink.log" 2>&1 &
  fi
  PIDS+=($!)
  /tmp/bin/xatu-go server --config "$RUN_DIR/coordinator.yaml" >"$RUN_DIR/coordinator.log" 2>&1 &
  PIDS+=($!)
  wait_http $MOCK/mock/stats || exit 1
  wait_http $SINK_CTL/stats || exit 1
  wait_tcp $COORD_PORT || exit 1
  docker exec xatu-postgres psql -q -U user -d xatu \
    -c "DELETE FROM relay_monitor_location WHERE meta_client_name = '$RM_NAME'" >/dev/null
  mock_mode "load=$LOAD&relay_unique=1&track=1&fail_pct=0&timeout_pct=0"
}

mock_mode() { curl -fsS -X POST "$MOCK/mock/mode?$1" >/dev/null; }

sink_mode() { curl -fsS -X POST "$SINK_CTL/mode" -d "$1" >/dev/null; }

START_COUNT=0
start_rm() {
  START_COUNT=$((START_COUNT + 1))
  "$BIN" relay-monitor --config "$RUN_DIR/config.yaml" >"$RUN_DIR/rm-$START_COUNT.log" 2>&1 &
  RM_PID=$!
  for _ in $(seq 1 300); do
    if ! kill -0 "$RM_PID" 2>/dev/null; then
      echo "relay-monitor exited during startup" >&2
      return 1
    fi
    curl -fsS -o /dev/null "$METRICS" 2>/dev/null && break
    sleep 0.1
  done
  for _ in $(seq 1 300); do
    grep -q 'xatu_relay_monitor_api_requests_total' <(curl -fsS "$METRICS" 2>/dev/null) && return 0
    kill -0 "$RM_PID" 2>/dev/null || return 1
    sleep 0.1
  done
}

alive() { [ -n "$RM_PID" ] && kill -0 "$RM_PID" 2>/dev/null; }

scrape() { curl -fsS --max-time 5 "$METRICS" >"$RUN_DIR/metrics-$1.txt" 2>/dev/null || : >"$RUN_DIR/metrics-$1.txt"; }

mock_stats() { curl -fsS "$MOCK/mock/stats" >"$RUN_DIR/mock-$1.json"; }

sink_stats() { curl -fsS "$SINK_CTL/stats" >"$RUN_DIR/sink-$1.json"; }

sink_events() { curl -fsS "$SINK_CTL/stats" | python3 -c 'import json,sys; print(json.load(sys.stdin)["events"])'; }

quiesce() {
  mock_mode "fail_pct=100&timeout_pct=0&truncate_pct=0&malformed_pct=0&reset_pct=0&stall_pct=0&fault_relays="
  local last=-1 stable=0
  for _ in $(seq 1 ${QUIESCE_MAX:-60}); do
    sleep 1
    local n
    n=$(sink_events)
    if [ "$n" = "$last" ]; then
      stable=$((stable + 1))
      [ $stable -ge 3 ] && break
    else
      stable=0
    fi
    last=$n
  done
}

SHUTDOWN_MS=
EXIT_CODE=
stop_rm() {
  local sig=${1:-TERM} t0 t1
  t0=$(now_ms)
  kill -s "$sig" "$RM_PID" 2>/dev/null
  wait "$RM_PID"
  EXIT_CODE=$?
  t1=$(now_ms)
  SHUTDOWN_MS=$((t1 - t0))
  RM_PID=
}

locations() {
  docker exec xatu-postgres psql -At -U user -d xatu -c \
    "SELECT relay_name, type, value FROM relay_monitor_location WHERE meta_client_name = '$RM_NAME' ORDER BY relay_name, type" 2>/dev/null
}

report() {
  python3 "$HERE/report.py" --dir "$RUN_DIR" --scenario "$SCENARIO" --impl "$IMPL" --relays "$RELAYS" \
    --exit-code "${EXIT_CODE:-}" --shutdown-ms "${SHUTDOWN_MS:-}" "$@"
}
