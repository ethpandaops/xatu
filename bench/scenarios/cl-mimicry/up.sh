#!/usr/bin/env bash
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

mkdir -p /tmp/bin
if [[ ! -x /tmp/bin/hermes-corpus ]]; then
  (cd "$REPO/rust/bench" && go build -o /tmp/bin/hermes-corpus "./mocks/hermes-corpus")
fi
if [[ ! -x /tmp/bin/cl-mimicry-go ]]; then
  (cd "$REPO/rust/bench" && go build -o /tmp/bin/cl-mimicry-go "./mocks/cl-mimicry-go")
fi
if [[ ! -x /tmp/bin/bench-sink ]]; then
  (cd "$REPO/rust/bench" && go build -o /tmp/bin/bench-sink "./tools/sink")
fi

if [[ ! -s "$STATE/corpus.ndjson" || ! -s "$STATE/committees.json" || "$(cat "$STATE/corpus.mode" 2>/dev/null)" != "$CORPUS_MODE" ]]; then
  /tmp/bin/hermes-corpus gen -mode "$CORPUS_MODE" -slots "$CORPUS_SLOTS" \
    -out "$STATE/corpus.ndjson" -committees "$STATE/committees.json" > "$STATE/corpus.json"
  echo "$CORPUS_MODE" > "$STATE/corpus.mode"
fi

if ! running sink; then
  nohup /tmp/bin/bench-sink -addr "$SINK_ADDR" > "$STATE/sink.log" 2>&1 &
  echo $! > "$STATE/sink.pid"
fi

for _ in $(seq 100); do
  curl -fs "http://$SINK_ADDR/stats" > /dev/null && exit 0
  sleep 0.1
done
echo "bench sink did not start" >&2
exit 1
