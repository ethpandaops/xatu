BENCH_DIR=/tmp/bench/sentry
REPO_ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../../.." && pwd)
MOCK_ADDR=127.0.0.1:25052
SINK_ADDR=127.0.0.1:25080
METRICS_ADDR=127.0.0.1:29190
MOCK_BIN=/tmp/bin/beacon-sse-mock
SINK_BIN=/tmp/bin/bench-sink
IDLE_RATES='{"attestation":20,"single_attestation":40,"contribution_and_proof":2,"head":0,"block":0,"block_gossip":0,"blob_sidecar":0,"voluntary_exit":0,"chain_reorg":0,"finalized_checkpoint":0}'
LOAD_RATES='{"attestation":150000,"single_attestation":150000,"contribution_and_proof":200,"head":5,"block":2,"block_gossip":2,"blob_sidecar":30,"voluntary_exit":1,"chain_reorg":0,"finalized_checkpoint":0}'
mkdir -p "$BENCH_DIR"

alive() {
	[ -f "$1" ] && kill -0 "$(cat "$1")" 2>/dev/null
}

set_rates() {
	curl -sf -X POST "http://$MOCK_ADDR/control" -d "{\"rates\":$1}" >/dev/null
}

dropped() {
	curl -sf "http://$METRICS_ADDR/metrics" 2>/dev/null |
		awk '/^xatu_processor_items_dropped_total/ {s += $NF} END {printf "%d", s}'
}
