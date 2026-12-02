#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/common.sh"
DURATION=${1:-60}
RATE=${2:-$DEFAULT_RATE}

dropped_items() {
  curl -sf "$METRICS_ADDR/metrics" | python3 -c '
import sys
print(int(sum(float(l.rsplit(" ", 1)[1]) for l in sys.stdin if l.startswith("xatu_processor_items_dropped_total{"))))'
}

curl -sf -XPOST "$SINK_ADDR/reset" > /dev/null
before=$(mock_stat requested)
announced_before=$(mock_stat announced)
ann_dropped_before=$(mock_stat ann_dropped)
dropped_before=$(dropped_items)
curl -sf -XPOST "$MOCK_CONTROL/rate?tps=$RATE" > /dev/null
sleep "$DURATION"
curl -sf -XPOST "$MOCK_CONTROL/rate?tps=0" > /dev/null
after=$(mock_stat requested)
announced_after=$(mock_stat announced)
exhausted=$(mock_stat exhausted)

last=-1
for _ in $(seq 1 30); do
  sleep 1
  now=$(curl -sf "$SINK_ADDR/stats" | python3 -c 'import json,sys; print(json.load(sys.stdin)["events"])')
  [ "$now" = "$last" ] && break
  last=$now
done
ann_dropped=$(( $(mock_stat ann_dropped) - ann_dropped_before ))
dropped=$(( $(dropped_items) - dropped_before ))

curl -sf "$SINK_ADDR/stats" | python3 -c '
import json, sys
s = json.load(sys.stdin)
duration, rate = float(sys.argv[1]), sys.argv[2]
pulled, announced = int(sys.argv[4]) - int(sys.argv[3]), int(sys.argv[7]) - int(sys.argv[6])
exhausted, dropped, ann_dropped = sys.argv[5] == "True", int(sys.argv[8]), int(sys.argv[9])
peers, overlap, extra = sys.argv[10], sys.argv[11], sys.argv[12]
common = (f"{peers} mock devp2p peers announce unique signed mainnet transactions (legacy/2930/1559/4844/7702, each hash "
          f"announced by {overlap} peers, every 20th pushed in full via Transactions){extra}")
measure = (" throughput = events at the http bench sink / (last - first receive). "
           "latency = sink receive time - event.date_time, which mimicry sets when it builds the event right after "
           "receiving the transaction; it includes the http sink batching (batchTimeout 1s, 512 events per batch). "
           "Events include the drain of hashes still outstanding when announcing stops.")
if rate == "max":
    notes = (common + " in a closed loop: at most 20000 hashes may be announced but not yet requested, so the "
             "announce rate tracks how fast mimicry pulls with GetPooledTransactions." + measure +
             f" Unique pool transactions pulled while announcing: {pulled} in {duration:.0f}s")
else:
    notes = (common + f" in an open loop at {float(rate):.0f} unique transactions/s "
             f"({float(rate) * int(overlap):.0f} hash announcements/s), in 100 ms ticks." + measure +
             f" Announced {announced} ({announced / duration:.0f}/s), pulled {pulled} while announcing; "
             f"xatu_processor_items_dropped_total increase {dropped}")
    if announced < 0.98 * float(rate) * duration:
        notes += "; WARNING: the mock announced under 98% of the offered rate"
if ann_dropped:
    notes += f"; WARNING: the mock dropped {ann_dropped} announcements because a peer connection backed up"
if exhausted:
    notes += "; WARNING: the pre-generated pool ran out during load, raise MIMICRY_POOL_TXS"
print(json.dumps({
    "events": s["events"],
    "throughput_eps": round(s["eps"], 1),
    "latency_ms": s["latency_ms"],
    "dropped": dropped,
    "notes": notes,
}))
' "$DURATION" "$RATE" "$before" "$after" "$exhausted" "$announced_before" "$announced_after" "$dropped" "$ann_dropped" "$MOCK_PEERS" "$MOCK_OVERLAP" "$SCENARIO_NOTE"
