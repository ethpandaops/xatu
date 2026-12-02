#!/usr/bin/env bash
# Compares cannon's `coordinator.type: clickhouse` between Go and Rust against
# the cannon scenario's synthetic beacon node (finality frozen at epoch 2590).
# Each implementation starts from an empty database, follows head and backfills
# to epoch $TARGET_EPOCH, then the cannon_location rows are compared (decoded
# values per type). Finally each implementation runs on the other's database,
# which must yield no events and no location changes, since both read the
# other's positions.
# Usage: cannon-coordinator.sh <go-binary> <rust-binary>
set -euo pipefail
GO="$1"
RUST="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/../scenarios/cannon/env.sh"
OUT="${OUT:-/tmp/bench/parity/cannon-coordinator}"
TARGET_EPOCH="${TARGET_EPOCH:-2586}"
RUN_SECONDS="${RUN_SECONDS:-90}"
mkdir -p "$OUT" "$STATE_DIR" "$BIN_DIR"

ch() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }

(cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/bench-sink" ./tools/sink && go build -o "$BIN_DIR/beacon-chain-mock" ./mocks/beacon-chain)
start beacon-mock "$BIN_DIR/beacon-chain-mock" -addr "$MOCK_ADDR" -seconds-per-slot 1 \
  -head-epoch "$HEAD_EPOCH" -anchor-epoch "$ANCHOR_EPOCH" -finalized-epoch "$FINALIZED_EPOCH" -validators 100000
start bench-sink "$BIN_DIR/bench-sink" -addr "$SINK_ADDR"
wait_http "http://$SINK_ADDR/stats" 30
wait_http "http://$MOCK_ADDR/eth/v1/node/version" 600
curl -sf -X POST "http://$MOCK_ADDR/mock/finalized?epoch=$FINALIZED_EPOCH" >/dev/null

config() {
  python3 - "$SCENARIO_DIR/config.yaml" "$1" "$TARGET_EPOCH" >"$OUT/$1.yaml" <<'PY'
import re, sys, yaml
text = re.sub(r"\$\{[A-Z_]+:-([^}]*)\}", r"\1", open(sys.argv[1]).read())
c = yaml.safe_load(text)
c["coordinator"] = {"type": "clickhouse", "clickhouse": {"dsn": f"clickhouse://localhost:9000/{sys.argv[2]}"}}
for d in c["derivers"]["consensus"].values():
    if "iterator" in d:
        d["iterator"]["backfill"]["toEpoch"] = int(sys.argv[3])
yaml.safe_dump(c, sys.stdout)
PY
}

events() { curl -sf "http://$SINK_ADDR/count" | jq .events; }

run() {
  local bin=$1 db=$2 name=$3 seconds=$4
  local before
  before=$(events)
  "$bin" cannon --config "$OUT/$db.yaml" >"$OUT/$name.log" 2>&1 &
  local pid=$!
  sleep "$seconds"
  kill -INT "$pid"
  wait "$pid" || true
  echo "$name: $(($(events) - before)) events"
}

locations() {
  ch --query "SELECT type, value, version FROM $1.cannon_location FINAL ORDER BY type FORMAT JSONEachRow" >"$OUT/$1.locations"
  python3 - "$OUT/$1.locations" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    r = json.loads(line)
    print(r["type"], json.dumps(json.loads(r["value"]), sort_keys=True))
PY
}

for db in cannon_coord_go cannon_coord_rust; do
  ch --query "DROP DATABASE IF EXISTS $db"
  ch --query "CREATE DATABASE $db"
  config "$db"
done

run "$GO" cannon_coord_go go "$RUN_SECONDS"
run "$RUST" cannon_coord_rust rust "$RUN_SECONDS"

locations cannon_coord_go >"$OUT/go.values"
locations cannon_coord_rust >"$OUT/rust.values"
ch --query "SHOW CREATE TABLE cannon_coord_go.cannon_location" --format TSVRaw | sed 's/cannon_coord_go/DB/' >"$OUT/go.table"
ch --query "SHOW CREATE TABLE cannon_coord_rust.cannon_location" --format TSVRaw | sed 's/cannon_coord_rust/DB/' >"$OUT/rust.table"

status=0
if diff -u "$OUT/go.table" "$OUT/rust.table"; then echo "table: identical"; else status=1; fi
if diff -u "$OUT/go.values" "$OUT/rust.values"; then
  echo "locations: identical ($(wc -l <"$OUT/go.values") types)"
  head -1 "$OUT/go.values"
else
  status=1
fi
done_types=$(grep -c "\"backfillEpoch\": \"$TARGET_EPOCH\", \"finalizedEpoch\": \"$FINALIZED_EPOCH\"" "$OUT/go.values" || true)
echo "types at finalized $FINALIZED_EPOCH, backfill $TARGET_EPOCH: $done_types"

rows_go=$(ch --query "SELECT count() FROM cannon_coord_go.cannon_location")
rows_rust=$(ch --query "SELECT count() FROM cannon_coord_rust.cannon_location")
run "$RUST" cannon_coord_go rust-on-go 30
run "$GO" cannon_coord_rust go-on-rust 30
locations cannon_coord_go >"$OUT/go.after"
locations cannon_coord_rust >"$OUT/rust.after"
cmp -s "$OUT/go.values" "$OUT/go.after" && echo "rust on go's positions: unchanged" || { echo "rust on go's positions: CHANGED"; status=1; }
cmp -s "$OUT/rust.values" "$OUT/rust.after" && echo "go on rust's positions: unchanged" || { echo "go on rust's positions: CHANGED"; status=1; }
echo "rows written: go $rows_go -> $(ch --query "SELECT count() FROM cannon_coord_go.cannon_location"), rust $rows_rust -> $(ch --query "SELECT count() FROM cannon_coord_rust.cannon_location")"

for name in beacon-mock bench-sink; do
  kill "$(cat "$STATE_DIR/$name.pid")" 2>/dev/null || true
  rm -f "$STATE_DIR/$name.pid"
done
exit $status
