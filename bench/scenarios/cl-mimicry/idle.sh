#!/usr/bin/env bash
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

stop_pid replay
events="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["events"])' "$STATE/corpus.json")"
slots="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["slots"])' "$STATE/corpus.json")"
rate="$(python3 -c "print(round($events / ($slots * 12.0), 1))")"
nohup /tmp/bin/hermes-corpus replay -addr "$INPUT_ADDR" -in "$STATE/corpus.ndjson" -rate "$rate" -loop -retime \
  > "$STATE/idle.log" 2>&1 &
echo $! > "$STATE/replay.pid"
echo "idle replay at ${rate} trace events/s" >&2
