#!/usr/bin/env bash
# Compares `xatu migrate clickhouse` between Go and Rust: each migrates its own
# fresh database, then every table's CREATE statement (database name
# normalised), the migration history in schema_migrations_xatu and the
# results of rerunning each binary on the other's database are compared.
# Usage: migrate.sh <go-binary> <rust-binary> [clickhouse-container]
set -euo pipefail
GO="$1"
RUST="$2"
CH="${3:-xatu-clickhouse-01}"
GO_DB=parity_migrate_go
RUST_DB=parity_migrate_rust
OUT="${OUT:-/tmp/bench/parity/migrate}"
mkdir -p "$OUT"

ch() { docker exec -i "$CH" clickhouse client "$@"; }

for db in "$GO_DB" "$RUST_DB"; do
  ch --query "DROP DATABASE IF EXISTS $db ON CLUSTER '{cluster}' SYNC"
done

"$GO" migrate clickhouse --dsn "clickhouse://localhost:9000/$GO_DB" 2>"$OUT/go.log"
"$RUST" migrate clickhouse --dsn "clickhouse://localhost:9000/$RUST_DB" 2>"$OUT/rust.log"

schema() {
  ch --query "SELECT name FROM system.tables WHERE database = '$1' ORDER BY name" | while read -r t; do
    printf '%s\n' "$(ch --query "SHOW CREATE TABLE $1.\`$t\`" --format TSVRaw </dev/null | sed "s/$1/DB/g")"
  done
}
history() {
  ch --query "SELECT version, dirty FROM $1.schema_migrations_xatu ORDER BY sequence FORMAT TSV"
}

schema "$GO_DB" >"$OUT/go.schema"
schema "$RUST_DB" >"$OUT/rust.schema"
history "$GO_DB" >"$OUT/go.history"
history "$RUST_DB" >"$OUT/rust.history"

status=0
tables=$(ch --query "SELECT count() FROM system.tables WHERE database = '$GO_DB'")
if diff -u "$OUT/go.schema" "$OUT/rust.schema" >"$OUT/schema.diff"; then
  echo "schema: identical ($tables tables)"
else
  echo "schema: DIFFERENT (see $OUT/schema.diff)"
  status=1
fi
if diff -u "$OUT/go.history" "$OUT/rust.history" >"$OUT/history.diff"; then
  echo "history: identical ($(wc -l <"$OUT/go.history") rows, last $(tail -1 "$OUT/go.history" | tr '\t' ' '))"
else
  echo "history: DIFFERENT (see $OUT/history.diff)"
  status=1
fi

"$RUST" migrate clickhouse --dsn "clickhouse://localhost:9000/$GO_DB" 2>"$OUT/rust-on-go.log"
"$GO" migrate clickhouse --dsn "clickhouse://localhost:9000/$RUST_DB" 2>"$OUT/go-on-rust.log"
for db in "$GO_DB" "$RUST_DB"; do
  rows=$(ch --query "SELECT count() FROM $db.schema_migrations_xatu")
  last=$(ch --query "SELECT version, dirty FROM $db.schema_migrations_xatu ORDER BY sequence DESC LIMIT 1" | tr '\t' ' ')
  echo "rerun on $db: $rows history rows, last version/dirty $last"
done
grep -h '"msg":"ClickHouse migrations applied"' "$OUT"/*.log | sed 's/"time":"[^"]*",//'
exit $status
