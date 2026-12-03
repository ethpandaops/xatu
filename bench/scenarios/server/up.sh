#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/common.sh"
mkdir -p "$BENCH_DIR"
build() {
  if [ ! -x "$1" ] || [ -n "$(find "$REPO_ROOT/rust/bench/mocks/$2" -newer "$1" -name '*.go')" ]; then
    (cd "$REPO_ROOT/rust/bench" && go build -o "$1" "./mocks/$2")
  fi
}
(cd "$REPO_ROOT" && docker compose -f docker-compose.yml -f "$REPO_ROOT/rust/bench/scenarios/server/kafka.compose.yaml" \
  up -d --no-build --wait xatu-kafka >/dev/null 2>&1)
build "$LOAD_BIN" server-load
if [ "$LOAD_MIX" = production ] && [ ! -s "$CORPUS" ]; then
  build "$PRODUCER_BIN" consumoor-producer
  "$PRODUCER_BIN" -mode encode -encoding protobuf -weights "$PRODUCTION_MIX" -count 20000 -seed 7 -out "$CORPUS" >/dev/null
fi
"$LOAD_BIN" -create-topics "$TOPICS"
