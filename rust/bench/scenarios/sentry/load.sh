#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"

duration=${1:-60}
offered=${2:-}
rates=$LOAD_RATES
open=false
if [ -n "$offered" ]; then
	rates=$(jq -cn --argjson l "$LOAD_RATES" --argjson r "$offered" '
		($l | del(.attestation, .single_attestation) | [.[]] | add) as $rest
		| ([($r - $rest) / 2, 0] | max | floor) as $half
		| $l + {attestation: $half, single_attestation: $half}')
	open=true
fi
dropped_before=$(dropped)

curl -sf -X POST "http://$SINK_ADDR/reset" >/dev/null
curl -sf -X POST "http://$MOCK_ADDR/control" -d "{\"reset\":true,\"open\":$open}" >/dev/null
set_rates "$rates"
sleep "$duration"
stats=$(curl -sf "http://$SINK_ADDR/stats")
mock=$(curl -sf "http://$MOCK_ADDR/control")
set_rates "$IDLE_RATES"
curl -sf -X POST "http://$MOCK_ADDR/control" -d '{"open":false}' >/dev/null
dropped_after=$(dropped)

jq -cn --argjson s "$stats" --argjson d "$duration" --argjson m "$mock" \
	--argjson offered "${offered:-null}" --argjson sink_dropped "$(( dropped_after - dropped_before ))" '
	([$m.sent[]] | add) as $sent
	| ([$m.dropped[]] | add) as $upstream_dropped
	| {
	events: $s.events,
	throughput_eps: (($s.events / $d) * 100 | round / 100),
	latency_ms: {p50: $s.latency_ms.p50, p95: $s.latency_ms.p95, p99: $s.latency_ms.p99},
	offered_eps: $offered,
	sse_events_sent: $sent,
	sse_events_offered_eps: ((($sent + $upstream_dropped) / $d) | round),
	dropped: ($sink_dropped + $upstream_dropped),
	dropped_sink_queue: $sink_dropped,
	dropped_upstream: $upstream_dropped,
	by_event: $s.by_event,
	notes: ((if $offered == null then "Mock beacon node floods one SSE stream per topic (mostly attestation and single_attestation, plus head/block/block_gossip/blob_sidecar/contribution_and_proof) as fast as sentry reads it" else "Mock beacon node offers a fixed rate (open loop: split evenly over attestation and single_attestation on top of the small head/block/block_gossip/blob_sidecar/contribution_and_proof rates) and drops SSE messages a lagging sentry does not read within its 8192-message buffer (dropped_upstream)" end)
		+ "; events = decorated events the http sink (100ms batch timeout) delivered to the bench sink during the window; sse_events_sent = SSE messages the mock delivered; dropped = dropped_sink_queue (increase of xatu_processor_items_dropped_total, sink queue full) + dropped_upstream. Latency = sink receive time minus event.date_time, which sentry sets on SSE receipt.")
}'
