#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
ROOT="$(cd ../../../.. && pwd)"
OUT="${OUT:-/tmp/bench/consumoor/golden}"
PER_EVENT="${1:-4}"
MUTATIONS="${2:-400}"
TABLES="${3:-}"
SEEDS="${4:-42 7 99}"
mkdir -p "$OUT"

cat > "$OUT/overlay.json" <<JSON
{"Replace": {"$ROOT/pkg/clickhouse/route/testfixture/testfixture.go": "$ROOT/rust/bench/mocks/consumoor-producer/fixture-overlay/testfixture.go.overlay"}}
JSON
rm -f "$OUT/fixtures.b64"
(cd "$ROOT" && GOLDEN_FIXTURE_OUT="$OUT/fixtures.b64" go test -overlay "$OUT/overlay.json" -count=1 -run 'Test' \
  ./pkg/clickhouse/route/beacon/... ./pkg/clickhouse/route/canonical/... ./pkg/clickhouse/route/execution/... \
  ./pkg/clickhouse/route/libp2p/... ./pkg/clickhouse/route/mev/... ./pkg/clickhouse/route/node/... >"$OUT/gotest.log" 2>&1) || {
  echo "go test failed (see $OUT/gotest.log)" >&2
}
echo "fixture events: $(sort -u "$OUT/fixtures.b64" | wc -l)" >&2

(cd "$ROOT/rust/bench" && go build -o "$OUT/consumoor-producer" "./mocks/consumoor-producer")
rm -f "$OUT/golden.jsonl"
fixtures="$OUT/fixtures.b64"
for seed in $SEEDS; do
  "$OUT/consumoor-producer" -mode golden -seed "$seed" -per-event "$PER_EVENT" -mutations "$MUTATIONS" \
    -fixtures "$fixtures" -out "$OUT/golden-$seed.jsonl" ${TABLES:+-tables "$TABLES"}
  fixtures=""
  cat "$OUT/golden-$seed.jsonl" >>"$OUT/golden.jsonl"
done

cd "$ROOT/rust"
CONSUMOOR_GOLDEN="$OUT/golden.jsonl" CONSUMOOR_GOLDEN_REPORT="$OUT/report.tsv" \
  cargo test -q -p xatu-clickhouse --lib golden -- --nocapture
