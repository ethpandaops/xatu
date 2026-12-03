#!/usr/bin/env bash
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
OUT=${OUT:-$HERE/results/matrix.jsonl}
REPEAT=${REPEAT:-3}
IMPLS=${IMPLS:-go rust}
ONLY=${ONLY:-}
mkdir -p "$(dirname "$OUT")"

scenarios=(
	"sigterm|sigterm --rate 5000 --duration 20"
	"sigterm-20k|sigterm --rate 20000 --duration 20"
	"sigkill|sigkill --rate 5000 --duration 20 --restart-delay 3"
	"sink-down|sink-outage --sink-mode down --outage 20 --duration 15"
	"sink-503|sink-outage --sink-mode error --outage 20 --duration 15"
	"sink-hang|sink-outage --sink-mode hang --outage 40 --duration 15"
	"sink-slow|sink-slow --rate 3000 --delay-ms 2000 --duration 30"
	"sink-slow-sigterm|sink-slow --rate 5000 --delay-ms 2000 --duration 20 --slow-shutdown"
	"sse-kick|sse-kick --kicks 3 --duration 15"
	"sse-replay|sse-kick --replay 500 --kicks 2 --duration 10"
	"beacon-restart|beacon-restart --outage 10 --duration 15"
	"beacon-503|beacon-503 --outage 10 --duration 15"
	"beacon-vanish|vanish --outage 10 --duration 60"
	"beacon-down-at-start|beacon-down-at-start --outage 15 --duration 10"
	"epoch-boundary|sigterm --slot-seconds 2 --duration 140"
	"duties-fail|fetch-fail --slot-seconds 2 --fail-paths /eth/v1/validator/duties/proposer,/eth/v1/beacon/states/head/committees --outage 70 --duration 70"
	"blocks-fail|fetch-fail --slot-seconds 2 --fail-paths /eth/v2/beacon/blocks --outage 30 --duration 20"
	"el-fail|el-fail --outage 20 --duration 30"
)

for entry in "${scenarios[@]}"; do
	name=${entry%%|*}
	args=${entry#*|}
	if [ -n "$ONLY" ] && [[ " $ONLY " != *" $name "* ]]; then
		continue
	fi
	for run in $(seq 1 "$REPEAT"); do
		for impl in $IMPLS; do
			bin=()
			case $impl in
			rust-*) bin=(--bin "/tmp/bin/xatu-$impl") && cli=rust ;;
			*) cli=$impl ;;
			esac
			line=$(timeout 900 python3 "$HERE/run.py" $args "$cli" "${bin[@]}" 2>>"${OUT%.jsonl}.err") || line='{}'
			jq -c --arg name "$name" --arg impl "$impl" --argjson run "$run" '. + {case: $name, impl: $impl, run: $run}' <<<"${line:-{\}}" | tee -a "$OUT"
		done
	done
done
