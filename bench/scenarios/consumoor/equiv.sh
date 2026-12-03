#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
HERE="$(pwd)"
ROOT="$(cd ../../../.. && pwd)"
PER_EVENT="${1:-20}"
TABLES="${2:-}"
GO_BIN="${GO_BIN:-/tmp/bin/xatu-go}"
RS_BIN="${RS_BIN:-$ROOT/rust/target/debug/xatu}"
PRODUCER="${PRODUCER:-/tmp/bin/consumoor-producer}"
OUT="${OUT:-/tmp/bench/consumoor/equiv}"
RUN="$(date +%s)"
TOPIC="bench-consumoor-equiv-$RUN"
mkdir -p "$OUT"
rm -f "$OUT"/*.tsv "$OUT"/*.diff

ch() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }

[ -x "$PRODUCER" ] || (cd "$ROOT/rust/bench" && go build -o "$PRODUCER" "./mocks/consumoor-producer")

TABLE_LIST=$("$PRODUCER" -list ${TABLES:+-tables "$TABLES"} 2>/dev/null | cut -f1 | sort -u)
echo "tables in corpus: $(echo "$TABLE_LIST" | wc -l)" >&2

for db in default devnets; do
  for t in $TABLE_LIST; do
    ch -q "TRUNCATE TABLE IF EXISTS $db.${t}_local ON CLUSTER '{cluster}' SYNC" >/dev/null
  done
done

"$PRODUCER" -mode equiv -topic "$TOPIC" -per-event "$PER_EVENT" ${TABLES:+-tables "$TABLES"} -encoding "${ENCODING:-json}" | tee "$OUT/produce.json" >&2
PRODUCED=$(sed -n 's/.*"produced":\([0-9]*\).*/\1/p' "$OUT/produce.json")

run_impl() {
  local name="$1" bin="$2" db="$3" port="$4"
  local dsn="$5"
  sed -e "s/__TOPIC__/$TOPIC/" -e "s/__GROUP__/bench-consumoor-equiv-$name-$RUN/" -e "s#__DSN__#$dsn#" -e "s/__DB__/$db/" -e "s/__PORT__/$port/" \
    "$HERE/equiv.yaml" > "$OUT/$name.yaml"
  "$bin" consumoor --config "$OUT/$name.yaml" > "$OUT/$name.log" 2>&1 &
  local pid=$!
  local consumed=0 last=-1 stable=0
  for _ in $(seq 1 240); do
    sleep 1
    if ! kill -0 "$pid" 2>/dev/null; then echo "$name exited early" >&2; tail -20 "$OUT/$name.log" >&2; return 1; fi
    local m
    m=$(curl -s "localhost:$port/metrics" || true)
    consumed=$(echo "$m" | awk '/^xatu_consumoor_messages_consumed_total/ {s+=$2} END {printf "%d", s}')
    local rows
    rows=$(echo "$m" | awk '/^xatu_consumoor_rows_written_total/ {s+=$2} END {printf "%d", s}')
    if [ "$consumed" -ge "$PRODUCED" ] && [ "$rows" = "$last" ]; then
      stable=$((stable + 1))
      [ "$stable" -ge 3 ] && break
    else
      stable=0
    fi
    last="$rows"
  done
  echo "$name consumed=$consumed rows_written=$last" >&2
  kill "$pid"; wait "$pid" 2>/dev/null || true
}

run_impl go "$GO_BIN" default 19101 clickhouse://default@localhost:9000
run_impl rust "$RS_BIN" devnets 19102 "${RS_DSN:-clickhouse://default@localhost:9000}"
ch -q "SYSTEM FLUSH DISTRIBUTED ON CLUSTER '{cluster}'" >/dev/null 2>&1 || true

same=0; differ=0; empty=0
for t in $TABLE_LIST; do
  cols=$(ch -q "SELECT arrayStringConcat(groupArray(if(type LIKE 'Map%', 'toString(mapSort(' || name || '))', if(type LIKE '%Float%', 'round(' || name || ', 6)', name))), ', ') FROM (SELECT name, type FROM system.columns WHERE database = 'default' AND table = '${t}_local' AND name != 'updated_date_time' AND default_kind NOT IN ('MATERIALIZED', 'ALIAS') ORDER BY position)")
  for db in default devnets; do
    ch -q "SELECT $cols FROM $db.${t}_local ORDER BY ALL FORMAT TSV" > "$OUT/$t.$db.tsv" 2>/dev/null || true
    for host in xatu-clickhouse-02; do
      docker exec -i "$host" clickhouse client -q "SELECT $cols FROM $db.${t}_local ORDER BY ALL FORMAT TSV" >> "$OUT/$t.$db.tsv" 2>/dev/null || true
    done
    sort -o "$OUT/$t.$db.tsv" "$OUT/$t.$db.tsv"
  done
  g=$(wc -l < "$OUT/$t.default.tsv"); r=$(wc -l < "$OUT/$t.devnets.tsv")
  if diff -q "$OUT/$t.default.tsv" "$OUT/$t.devnets.tsv" >/dev/null; then
    if [ "$g" -eq 0 ]; then empty=$((empty + 1)); echo "EMPTY  $t"; else same=$((same + 1)); echo "SAME   $t rows=$g"; fi
  else
    differ=$((differ + 1))
    diff "$OUT/$t.default.tsv" "$OUT/$t.devnets.tsv" > "$OUT/$t.diff" || true
    echo "DIFF   $t go_rows=$g rust_rows=$r ($(grep -c '^[<>]' "$OUT/$t.diff") differing lines)"
  fi
done
echo "summary: same=$same differ=$differ empty=$empty produced=$PRODUCED topic=$TOPIC"
