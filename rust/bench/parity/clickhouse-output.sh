#!/usr/bin/env bash
# Compares the `clickhouse` output between Go and Rust: each runs cannon against
# the cannon scenario's synthetic beacon node from an empty position (positions
# in a clickhouse coordinator), backfilling to epoch $TARGET_EPOCH, and writes
# through a `clickhouse` output, Go into `default` and Rust into `devnets`.
# Every canonical_* table's distinct rows are then compared on both nodes,
# ignoring updated_date_time, event_date_time and meta_client_id; rows written
# more than once (retried inserts, which ReplacingMergeTree collapses) are
# counted separately.
# Go uses the native protocol; RS_DSN sets Rust's server (default
# clickhouse://localhost:9000, or http://localhost:8123 for the HTTP interface).
# Usage: clickhouse-output.sh <go-binary> <rust-binary>
set -euo pipefail
GO="$1"
RUST="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/../scenarios/cannon/env.sh"
OUT="${OUT:-/tmp/bench/parity/clickhouse-output}"
TARGET_EPOCH="${TARGET_EPOCH:-2586}"
RUN_SECONDS="${RUN_SECONDS:-90}"
RS_DSN="${RS_DSN:-clickhouse://localhost:9000}"
mkdir -p "$OUT" "$STATE_DIR" "$BIN_DIR"
rm -f "$OUT"/*.tsv "$OUT"/*.diff

ch() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }

(cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/bench-sink" ./tools/sink && go build -o "$BIN_DIR/beacon-chain-mock" ./mocks/beacon-chain)
start beacon-mock "$BIN_DIR/beacon-chain-mock" -addr "$MOCK_ADDR" -seconds-per-slot 1 \
  -head-epoch "$HEAD_EPOCH" -anchor-epoch "$ANCHOR_EPOCH" -finalized-epoch "$FINALIZED_EPOCH" -validators 100000
wait_http "http://$MOCK_ADDR/eth/v1/node/version" 600
curl -sf -X POST "http://$MOCK_ADDR/mock/finalized?epoch=$FINALIZED_EPOCH" >/dev/null

config() {
  python3 - "$SCENARIO_DIR/config.yaml" "$1" "$2" "$3" "$TARGET_EPOCH" >"$OUT/$1.yaml" <<'PY'
import re, sys, yaml
text = re.sub(r"\$\{[A-Z_]+:-([^}]*)\}", r"\1", open(sys.argv[1]).read())
c = yaml.safe_load(text)
name, dsn, db, epoch = sys.argv[2], sys.argv[3], sys.argv[4], int(sys.argv[5])
c["coordinator"] = {"type": "clickhouse", "clickhouse": {"dsn": f"{dsn}/chout_coord_{name}"}}
c["outputs"] = [{"name": "clickhouse", "type": "clickhouse",
                 "config": {"dsn": f"{dsn}/{db}", "defaults": {"insertSettings": {"insert_quorum": 0}}}}]
for d in c["derivers"]["consensus"].values():
    if "iterator" in d:
        d["iterator"]["backfill"]["toEpoch"] = epoch
yaml.safe_dump(c, sys.stdout)
PY
}

TABLES=$(ch --query "SELECT name FROM system.tables WHERE database = 'default' AND name LIKE 'canonical\\_%\\_local' AND name NOT LIKE 'canonical\\_execution%' ORDER BY name")
for db in default devnets; do
  for t in $TABLES; do
    ch --query "TRUNCATE TABLE IF EXISTS $db.$t ON CLUSTER '{cluster}' SYNC" >/dev/null
  done
done
for name in go rust; do
  ch --query "DROP DATABASE IF EXISTS chout_coord_$name"
  ch --query "CREATE DATABASE chout_coord_$name"
done
config go clickhouse://localhost:9000 default
config rust "$RS_DSN" devnets

run() {
  local bin=$1 name=$2
  "$bin" cannon --config "$OUT/$name.yaml" >"$OUT/$name.log" 2>&1 &
  local pid=$!
  sleep "$RUN_SECONDS"
  kill -INT "$pid"
  wait "$pid" || true
}

run "$GO" go
run "$RUST" rust
ch --query "SYSTEM FLUSH DISTRIBUTED ON CLUSTER '{cluster}'" >/dev/null 2>&1 || true

same=0; differ=0; empty=0
for t in $TABLES; do
  cols=$(ch --query "SELECT arrayStringConcat(groupArray(if(type LIKE 'Map%', 'toString(mapSort(' || name || '))', name)), ', ') FROM (SELECT name, type FROM system.columns WHERE database = 'default' AND table = '$t' AND name NOT IN ('updated_date_time', 'event_date_time', 'meta_client_id') AND default_kind NOT IN ('MATERIALIZED', 'ALIAS') ORDER BY position)")
  for db in default devnets; do
    for host in xatu-clickhouse-01 xatu-clickhouse-02; do
      docker exec -i "$host" clickhouse client --query "SELECT $cols FROM $db.$t FORMAT TSV" </dev/null
    done | sort >"$OUT/$t.$db.all.tsv"
    sort -u "$OUT/$t.$db.all.tsv" >"$OUT/$t.$db.tsv"
  done
  g=$(wc -l <"$OUT/$t.default.tsv")
  r=$(wc -l <"$OUT/$t.devnets.tsv")
  repeats="go_repeated=$(($(wc -l <"$OUT/$t.default.all.tsv") - g)) rust_repeated=$(($(wc -l <"$OUT/$t.devnets.all.tsv") - r))"
  if diff -q "$OUT/$t.default.tsv" "$OUT/$t.devnets.tsv" >/dev/null; then
    if [ "$g" -eq 0 ]; then empty=$((empty + 1)); else same=$((same + 1)); echo "SAME   $t rows=$g $repeats"; fi
  else
    differ=$((differ + 1))
    diff "$OUT/$t.default.tsv" "$OUT/$t.devnets.tsv" >"$OUT/$t.diff" || true
    echo "DIFF   $t go_rows=$g rust_rows=$r $repeats"
  fi
done
echo "summary: same=$same differ=$differ empty=$empty rust_dsn=$RS_DSN"

kill "$(cat "$STATE_DIR/beacon-mock.pid")" 2>/dev/null || true
rm -f "$STATE_DIR/beacon-mock.pid"
[ "$differ" -eq 0 ] && [ "$same" -gt 0 ]
