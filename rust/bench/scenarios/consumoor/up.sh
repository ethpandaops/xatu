#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"

cd "$ROOT"
docker compose up -d --quiet-pull xatu-clickhouse-zookeeper-01 xatu-clickhouse-zookeeper-02 \
  xatu-clickhouse-zookeeper-03 xatu-clickhouse-01 xatu-clickhouse-02 >/dev/null 2>&1
for _ in $(seq 1 120); do ch -q "SELECT 1" >/dev/null 2>&1 && break; sleep 1; done
if [ "$(ch -q "EXISTS TABLE default.beacon_api_eth_v1_events_attestation_local")" != "1" ]; then
  docker compose up xatu-clickhouse-db-init xatu-clickhouse-migrator >/dev/null 2>&1
fi

SRC=rust/bench/mocks/consumoor-producer
if [ ! -x "$PRODUCER" ] || [ -n "$(find "$SRC" -name '*.go' -newer "$PRODUCER")" ]; then
  (cd rust/bench && go build -o "$PRODUCER" ./mocks/consumoor-producer)
fi
if [ ! -s "$CORPUS" ]; then
  "$PRODUCER" -mode encode -tables '^beacon_api_eth_' -topic "$TOPIC_PREFIX" -count "$EVENTS" -uniform \
    -encoding json -out "$CORPUS.tmp" >"$STATE/encode.json" 2>"$STATE/encode.log"
  mv "$CORPUS.tmp" "$CORPUS"
fi

stop_blocker

if [ "$BACKLOG" != 0 ] && [ "$("$PRODUCER" -mode backlog -topic "$TOPIC_PREFIX")" != "$BACKLOG" ]; then
  "$PRODUCER" -mode reset -topic "$TOPIC_PREFIX" -group-prefix "$GROUP_PREFIX" -partitions 4 >"$STATE/reset.json"
  "$PRODUCER" -mode replay -in "$CORPUS" >"$STATE/replay.json" 2>"$STATE/replay.log"
  [ "$("$PRODUCER" -mode backlog -topic "$TOPIC_PREFIX")" = "$BACKLOG" ]
else
  "$PRODUCER" -mode reset -keep-topics -topic "$TOPIC_PREFIX" -group-prefix "$GROUP_PREFIX" >"$STATE/reset.json"
fi

for t in $(ch -q "SELECT name FROM system.tables WHERE database = 'default' AND engine LIKE '%MergeTree' AND (name LIKE 'beacon_api_eth_%' OR name LIKE 'canonical_beacon_%')"); do
  ch -q "TRUNCATE TABLE default.$t ON CLUSTER '{cluster}' SYNC" >/dev/null
done

rm -f "$STATE/block.json"
setsid "$PRODUCER" -mode block -topic "$TOPIC_PREFIX" -group-prefix "$GROUP_PREFIX" >"$STATE/block.json" 2>"$STATE/block.log" </dev/null &
echo $! >"$STATE/block.pid"
for _ in $(seq 1 120); do
  grep -q blocking_groups "$STATE/block.json" 2>/dev/null && exit 0
  kill -0 "$(cat "$STATE/block.pid")" 2>/dev/null || break
  sleep 0.5
done
echo "blocker did not take the consumer groups" >&2
cat "$STATE/block.log" >&2
exit 1
