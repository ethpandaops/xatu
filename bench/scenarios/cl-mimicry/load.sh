#!/usr/bin/env bash
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

duration="${1:-30}"
rate="${2:-0}"

metric() {
  curl -fs "$METRICS_URL" | python3 -c 'import sys; print(int(sum(float(l.split()[-1]) for l in sys.stdin if sys.argv[1] in l and not l.startswith("#"))))' "$1"
}
stop_pid replay
sleep 2
curl -fs -X POST "http://$SINK_ADDR/reset" > /dev/null
dropped_before="$(metric items_dropped_total)"
produced_before="$(metric decorated_event_total)"

replay="$(/tmp/bin/hermes-corpus replay -addr "$INPUT_ADDR" -in "$STATE/corpus.ndjson" -loop -retime \
  -conns "${LOAD_CONNS:-2}" -rate "$rate" -duration "${duration}s" 2> "$STATE/load.log")"

prev=-1
for _ in $(seq 60); do
  sleep 1
  cur="$(curl -fs "http://$SINK_ADDR/stats" | python3 -c 'import json,sys; print(json.load(sys.stdin)["events"])')"
  [[ "$cur" == "$prev" ]] && break
  prev="$cur"
done
stats="$(curl -fs "http://$SINK_ADDR/stats")"
dropped_after="$(metric items_dropped_total)"
produced_after="$(metric decorated_event_total)"

DROPPED="$((dropped_after - dropped_before))" PRODUCED="$((produced_after - produced_before))" REPLAY="$replay" STATS="$stats" DURATION="$duration" python3 - <<'PY'
import json, os
replay = json.loads(os.environ["REPLAY"])
stats = json.loads(os.environ["STATS"])
seconds = replay["seconds"] or float(os.environ["DURATION"])
out = {
    "events": replay["sent"],
    "throughput_eps": round(replay["sent"] / seconds, 1),
    "latency_ms": stats["latency_ms"],
    "xatu_events": stats["events"],
    "xatu_eps": round(stats["eps"], 1),
    "xatu_produced": int(os.environ["PRODUCED"]),
    "dropped": int(os.environ["PRODUCED"]) - stats["events"],
    "xatu_dropped": int(os.environ["DROPPED"]),
    "notes": (
        "events/throughput_eps = Hermes trace events consumed (corpus replayed over TCP at the offered rate, or at max rate "
        "paced by back-pressure without one; timestamps restamped at send); xatu_events/xatu_eps = decorated events "
        "received by the bench sink via the http output, rate between first and last receipt; xatu_produced = decorated events the processor emitted; dropped = produced - received, the events lost to the full async output queue (xatu_dropped, the drop counter, counts one per rejected write and so undercounts); latency = sink receive time - event.date_time "
        "(= trace send time), so it includes the 1s http batch timeout"
    ),
}
print(json.dumps(out))
PY
