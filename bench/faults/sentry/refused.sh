#!/usr/bin/env bash
# Runs the Go and Rust sentries side by side for DURATION seconds against beacon-sse mocks that refuse
# the attestation, blob_sidecar and fast_confirmation subscriptions with 400 (as Nimbus and Grandine do)
# and serve Lighthouse's fork choice, then kicks every stream once and prints, per implementation, the
# refused subscription requests per topic, the "Failed to subscribe to event stream" lines, the time to
# reconnect after the kick, and how many fork choice snapshots match the other implementation's.
set -euo pipefail
DURATION=${1:-2700}
HERE=$(cd "$(dirname "$0")" && pwd)
REPO_ROOT=$(cd "$HERE/../../.." && pwd)
WORK=${WORK:-/tmp/bench/faults/sentry-refused}
declare -A BIN=([go]=/tmp/bin/xatu-go [rust]=/tmp/bin/xatu-rust) MOCK=([go]=26052 [rust]=26152) SINK=([go]=26080 [rust]=26180) METRICS=([go]=29290 [rust]=29390)
REFUSED=attestation,blob_sidecar,fast_confirmation
rm -rf "$WORK" && mkdir -p "$WORK"
(cd "$REPO_ROOT/bench" && go build -o "$WORK/beacon-sse-mock" ./mocks/beacon-sse)

cleanup() { for f in "$WORK"/*.pid; do kill "$(cat "$f")" 2>/dev/null || true; done; }
trap cleanup EXIT

for impl in go rust; do
  cat >"$WORK/sentry-$impl.yaml" <<YAML
logging: info
metricsAddr: "127.0.0.1:${METRICS[$impl]}"
name: refused-$impl
ntpServer: time.google.com
ethereum:
  beaconNodeAddress: http://127.0.0.1:${MOCK[$impl]}
  beaconSubscriptions: [attestation, blob_sidecar, fast_confirmation, head, block, single_attestation]
beaconCommittees:
  enabled: false
proposerDuty:
  enabled: false
forkChoice:
  enabled: true
  interval:
    enabled: true
    every: 30s
outputs:
  - name: rec
    type: http
    config:
      address: http://127.0.0.1:${SINK[$impl]}/
      batchTimeout: 1s
YAML
  "$WORK/beacon-sse-mock" -addr "127.0.0.1:${MOCK[$impl]}" -refuse-topics "$REFUSED" -lighthouse-fork-choice \
    -rates single_attestation=5 >"$WORK/mock-$impl.log" 2>&1 &
  echo $! >"$WORK/mock-$impl.pid"
  python3 - "${SINK[$impl]}" "$WORK/events-$impl.jsonl" >"$WORK/sink-$impl.log" 2>&1 <<'PY' &
import gzip, sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
port, out = int(sys.argv[1]), open(sys.argv[2], "ab", buffering=0)
class H(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length", 0)))
        if self.headers.get("Content-Encoding") == "gzip":
            body = gzip.decompress(body)
        out.write(body.rstrip(b"\n") + b"\n")
        self.send_response(200)
        self.end_headers()
    def log_message(self, *a):
        pass
ThreadingHTTPServer(("127.0.0.1", port), H).serve_forever()
PY
  echo $! >"$WORK/sink-$impl.pid"
done
sleep 2
for impl in go rust; do
  "${BIN[$impl]}" sentry --config "$WORK/sentry-$impl.yaml" >"$WORK/sentry-$impl.log" 2>&1 &
  echo $! >"$WORK/sentry-$impl.pid"
done
sleep "$DURATION"

declare -A RECONNECT_MS BEFORE
kicks=()
for impl in go rust; do
  BEFORE[$impl]=$(curl -sf "http://127.0.0.1:${MOCK[$impl]}/control" | jq '.subscribes.head')
  curl -sf -X POST "http://127.0.0.1:${MOCK[$impl]}/control" -d '{"kick":true}' >/dev/null &
  kicks+=($!)
done
wait "${kicks[@]}"
t0=$(date +%s%N)
reconnected=0
while [[ $reconnected -lt 2 && $(( ($(date +%s%N) - t0) / 1000000 )) -lt 30000 ]]; do
  for impl in go rust; do
    [[ -n ${RECONNECT_MS[$impl]:-} ]] && continue
    n=$(curl -sf "http://127.0.0.1:${MOCK[$impl]}/control" | jq '.subscribes.head')
    if [[ $n -gt ${BEFORE[$impl]} ]]; then
      RECONNECT_MS[$impl]=$(( ($(date +%s%N) - t0) / 1000000 ))
      reconnected=$((reconnected + 1))
    fi
  done
  sleep 0.05
done

for impl in go rust; do
  jq -cn --arg impl "$impl" \
    --argjson refused "$(curl -sf "http://127.0.0.1:${MOCK[$impl]}/control" | jq '.refused')" \
    --argjson errors "$(grep -c 'Failed to subscribe to event stream' "$WORK/sentry-$impl.log" || true)" \
    --argjson reconnect "${RECONNECT_MS[$impl]:-null}" \
    '{impl: $impl, seconds: '"$DURATION"', refused_requests: $refused, subscribe_error_lines: $errors, reconnect_after_kick_ms: $reconnect}'
done
python3 - "$WORK" <<'PY'
import json, sys
name = "BEACON_API_ETH_V1_DEBUG_FORK_CHOICE_V2"
def snapshots(impl):
    out = {}
    for line in open(f"{sys.argv[1]}/events-{impl}.jsonl"):
        e = json.loads(line)
        if e["event"]["name"] == name:
            d = e[name]
            out[max(int(n["slot"]) for n in d["fork_choice_nodes"])] = d
    return out
g, r = snapshots("go"), snapshots("rust")
common = set(g) & set(r)
print(json.dumps({"fork_choice_snapshots": {"go": len(g), "rust": len(r), "same_head": len(common), "identical": sum(g[k] == r[k] for k in common)}}))
PY
