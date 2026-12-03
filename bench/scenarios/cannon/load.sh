#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
duration=${1:-60}

if [[ $# -ge 2 ]]; then
  [[ $FOLLOW_HEAD == true ]] || { echo "load.sh <seconds> <slots/s> needs CANNON_BENCH_FOLLOW_HEAD=true" >&2; exit 1; }
  exec python3 "$SCENARIO_DIR/follow.py" "$duration" "$2"
fi

stats() { curl -sf "http://$SINK_ADDR/stats"; }
count() { jq -r "$1" <<<"$2"; }

curl -sf -X POST "http://$SINK_ADDR/reset" >/dev/null
set_locations "$FINALIZED_EPOCH" "$FINALIZED_EPOCH"

for _ in $(seq 1 600); do
  [[ $(stats | jq .events) -gt 0 ]] && break
  sleep 0.1
done

s0=$(stats); f0=$(blocks_fetched); t0=$(date +%s.%N)
sleep "$duration"
s1=$(stats); f1=$(blocks_fetched); t1=$(date +%s.%N)

events=$(( $(count .events "$s1") - $(count .events "$s0") ))
blocks=$(( $(count '.by_event.BEACON_API_ETH_V2_BEACON_BLOCK_V2 // 0' "$s1") - $(count '.by_event.BEACON_API_ETH_V2_BEACON_BLOCK_V2 // 0' "$s0") ))
bytes=$(( $(count .bytes "$s1") - $(count .bytes "$s0") ))
elapsed=$(echo "$t1 - $t0" | bc -l)
jq -cn --argjson events "$events" --argjson blocks "$blocks" --argjson bytes "$bytes" --argjson elapsed "$elapsed" --argjson fetched "$((f1 - f0))" \
  --argjson from "$FINALIZED_EPOCH" --argjson to "$TO_EPOCH" '{
  events: $events,
  throughput_eps: ($events / $elapsed),
  blocks_per_s: ($blocks / $elapsed),
  blocks_fetched_per_s: ($fetched / $elapsed),
  notes: "load: all 19 enabled consensus derivers backfill from epoch \($from - 1) down to \($to) of a synthetic Deneb chain (1s slots, 150-220 txs, 128 attestations, 16 withdrawals and 0-6 blobs per block, 100k validators) through the http sink with sync shipping; counted for the window starting at the first delivered event. blocks/s=\($blocks / $elapsed | . * 10 | floor / 10) (BEACON_BLOCK_V2 events), blocks fetched/s=\($fetched / $elapsed | floor) (xatu_cannon_ethereum_blocks_fetched_total, which counts every deriver lookup including cache hits), sink MB/s=\($bytes / $elapsed / 1048576 | . * 10 | floor / 10). Latency omitted: backfilled events are historical."
}'
