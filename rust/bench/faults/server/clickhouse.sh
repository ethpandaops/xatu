#!/usr/bin/env bash
# usage: clickhouse.sh <go|rust> <sigterm|sigkill|outage|pause>
# The clickhouse output under faults: CreateEvents load into a server whose only output writes HEAD_V2 events
# straight to ClickHouse, while the server gets SIGTERM, or SIGKILL and a restart, or the ClickHouse node it dials
# is stopped (outage) or frozen (pause) for OUTAGE seconds. Rows are matched back to event ids through the block
# root, which the load generator sets to the event's sequence number. Inserts through the Distributed table are
# acknowledged before they reach the other shard, so both nodes' queues are flushed before counting.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
MODE="$2"
LOAD_SECONDS="${LOAD_SECONDS:-30}"
FAULT_AFTER="${FAULT_AFTER:-8}"
OUTAGE="${OUTAGE:-20}"
export RATE="${RATE:-2000}"
CH=(docker exec -i xatu-clickhouse-02 clickhouse client)

RUN="ch-$MODE-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
mkdir -p "$DIR"
build_tool
(cd "$REPO_ROOT" && docker compose up -d --no-build --wait xatu-clickhouse-01 xatu-clickhouse-02 >/dev/null 2>&1)
if [ "$("${CH[@]}" -q "EXISTS TABLE default.beacon_api_eth_v1_events_head")" != "1" ]; then
  (cd "$REPO_ROOT" && docker compose up xatu-clickhouse-db-init xatu-clickhouse-migrator >/dev/null 2>&1)
fi

cat >"$DIR/config.yaml" <<EOF
logging: info
addr: "$GRPC_ADDR"
metricsAddr: "127.0.0.1:19301"
ntpServer: time.google.com
persistence:
  enabled: false
store:
  type: memory
geoip:
  enabled: false
services:
  coordinator:
    enabled: false
  eventIngester:
    enabled: true
    clientNameSalt: fault-salt
    outputs:
      - name: clickhouse
        type: clickhouse
        config:
          dsn: ${CLICKHOUSE_DSN:-clickhouse://default@127.0.0.1:9000/default}
          restrictToTablePrefixes: [beacon_api_eth_v1_events_head]
EOF

start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
start_load "$DIR" "$RUN" "$LOAD_SECONDS"
sleep "$FAULT_AFTER"
EXTRA=""
case "$MODE" in
  sigterm)
    stop_server TERM
    EXTRA="\"term_exit_code\": $EXIT_CODE, \"term_shutdown_s\": $STOP_SECONDS, "
    cp "$DIR/metrics.last" "$DIR/metrics.first"
    sleep 1
    start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
    ;;
  sigkill)
    stop_server KILL
    cp "$DIR/metrics.last" "$DIR/metrics.first"
    sleep 1
    start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
    ;;
  outage | pause)
    if [ "$MODE" = outage ]; then docker stop xatu-clickhouse-01 >/dev/null; else docker pause xatu-clickhouse-01 >/dev/null; fi
    sleep "$OUTAGE"
    if [ "$MODE" = outage ]; then docker start xatu-clickhouse-01 >/dev/null; else docker unpause xatu-clickhouse-01 >/dev/null; fi
    echo '{}' >"$DIR/metrics.first"
    ;;
esac
echo "$SERVER_PID" >"$DIR/server.pid"
wait "$LOAD_PID"
sleep "${SETTLE:-5}"
stop_server TERM
stop_watch
add_metrics "$(cat "$DIR/metrics.first")" "$(cat "$DIR/metrics.last")" >"$DIR/metrics.total"

for node in xatu-clickhouse-01 xatu-clickhouse-02; do
  docker exec -i "$node" clickhouse client -q "SYSTEM FLUSH DISTRIBUTED default.beacon_api_eth_v1_events_head" >/dev/null 2>&1
done
"${CH[@]}" -q "SELECT block FROM default.beacon_api_eth_v1_events_head WHERE meta_client_name = '$RUN' FORMAT TSV" |
  python3 -c "import sys; [print(f'$RUN-{int(l.strip(), 16)}') for l in sys.stdin if l.strip()]" >"$DIR/clickhouse.ids"
tally "$DIR/requests.log" "$RUN" "$DIR/clickhouse.ids" >"$DIR/clickhouse.tally.json"
result_json "$DIR" "clickhouse-$MODE" "$IMPL" clickhouse "{$EXTRA\"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS, \"dir\": \"$DIR\"}"
