#!/usr/bin/env bash
# usage: big-insert.sh <label> [native|http]
# A cannon-sized insert under a short queryTimeout: insert-driver writes ROWS identical rows in one batch to a Distributed
# table (insert_distributed_sync=1, rand() sharding over the compose cluster's two shards) as a user without the KILL grant,
# while a materialized sleepEachRow column keeps every insert slower than the timeout for SLOW_FOR seconds. Prints one JSON
# line: rows committed and duplicated, the driver's result (flush outcome, retries, chgo_pool_* gauges afterwards), and
# every initial and shard-2 insert from system.query_log as [start s, end s, exception code, written rows] relative to
# the driver's start. DRIVER selects the driver binary (default: built from this checkout into $FAULT_WORK).
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
LABEL="$1"
PROTO="${2:-native}"
ROWS="${ROWS:-1050000}"
TIMEOUT="${TIMEOUT:-2s}"
SLOW_FOR="${SLOW_FOR:-8}"
SLEEP="${SLEEP:-0.000005}"
RETRIES="${RETRIES:-6}"
WORK="${FAULT_WORK:-/tmp/faults/clickhouse}"
mkdir -p "$WORK"
if [ -z "${DRIVER:-}" ]; then
  (cd "$HERE/insert-driver" && CARGO_TARGET_DIR="$WORK/target" cargo build --release -q) || exit 1
  DRIVER="$WORK/target/release/insert-driver"
fi
DB="big_insert_$(date +%s%N | cut -c1-13)"
c1() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }
c2() { docker exec -i xatu-clickhouse-02 clickhouse client "$@"; }
c1 -q "CREATE DATABASE $DB ON CLUSTER '{cluster}'" >/dev/null
c1 -q "CREATE TABLE $DB.head_local ON CLUSTER '{cluster}' AS default.beacon_api_eth_v1_events_head_local ENGINE = MergeTree ORDER BY tuple()" >/dev/null
c1 -q "CREATE TABLE $DB.beacon_api_eth_v1_events_head ON CLUSTER '{cluster}' AS default.beacon_api_eth_v1_events_head_local ENGINE = Distributed('{cluster}', $DB, head_local, rand())" >/dev/null
c1 -q "ALTER TABLE $DB.head_local ON CLUSTER '{cluster}' ADD COLUMN slow UInt8 MATERIALIZED sleepEachRow($SLEEP)" >/dev/null
for c in c1 c2; do
  $c -q "CREATE USER IF NOT EXISTS nokill IDENTIFIED WITH no_password"
  $c -q "GRANT INSERT, SELECT ON $DB.* TO nokill"
done
case "$PROTO" in
  native) DSN="clickhouse://nokill@127.0.0.1:9000/$DB" ;;
  http) DSN="http://nokill@127.0.0.1:8123/$DB" ;;
  *) echo "unknown protocol $PROTO" >&2; exit 2 ;;
esac
T0=$(date +%s.%N)
(sleep "$SLOW_FOR"; c1 -q "ALTER TABLE $DB.head_local ON CLUSTER '{cluster}' DROP COLUMN slow" >/dev/null; date +%s.%N >"$WORK/$DB.fast") &
OUT=$(/usr/bin/time -f "%M" -o "$WORK/$DB.rss" "$DRIVER" "$DSN" "$ROWS" "$TIMEOUT" "$RETRIES" 2>"$WORK/$DB.log" | tail -1)
wait
sleep 5
for c in c1 c2; do
  $c -q "SYSTEM FLUSH DISTRIBUTED $DB.beacon_api_eth_v1_events_head" >/dev/null 2>&1
  $c -q "SYSTEM FLUSH LOGS"
done
COMMITTED=$(c1 -q "SELECT count() FROM $DB.beacon_api_eth_v1_events_head")
REL="round(toUnixTimestamp64Micro(query_start_time_microseconds) / 1e6 - $T0, 2), round(toUnixTimestamp64Micro(event_time_microseconds) / 1e6 - $T0, 2), exception_code, written_rows"
INITIAL=$(c1 -q "SELECT $REL FROM system.query_log WHERE is_initial_query AND query_kind = 'Insert' AND type != 'QueryStart' AND has(databases, '$DB') AND user = 'nokill' ORDER BY 1 FORMAT JSONCompactEachRow" | paste -sd,)
SHARD2=$(c2 -q "SELECT $REL FROM system.query_log WHERE NOT is_initial_query AND query_kind = 'Insert' AND type != 'QueryStart' AND has(databases, '$DB') ORDER BY 1 FORMAT JSONCompactEachRow" | paste -sd,)
python3 - "$LABEL" "$PROTO" "$ROWS" "$TIMEOUT" "$COMMITTED" "$(echo "$(cat "$WORK/$DB.fast") - $T0" | bc)" "${OUT:-null}" "[$INITIAL]" "[$SHARD2]" "$(cat "$WORK/$DB.rss")" <<'PY'
import json, sys
label, proto, rows, timeout, committed, fast, out, initial, shard2, rss = sys.argv[1:]
rows, committed = int(rows), int(committed)
print(json.dumps({
    "label": label, "proto": proto, "rows": rows, "query_timeout": timeout, "slow_until_s": round(float(fast), 1),
    "committed": committed, "dup_rows": max(committed - rows, 0), "driver": json.loads(out),
    "driver_max_rss_mb": round(int(rss) / 1024), "initial_inserts": json.loads(initial), "shard2_inserts": json.loads(shard2),
}))
PY
c1 -q "DROP DATABASE $DB ON CLUSTER '{cluster}' SYNC" >/dev/null
