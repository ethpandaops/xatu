#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
mkdir -p "$STATE_DIR" "$BIN_DIR"

[[ -x $BIN_DIR/xatu-go ]] || (cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/xatu-go" github.com/ethpandaops/xatu)
[[ -x $BIN_DIR/bench-sink ]] || (cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/bench-sink" "./tools/sink")
(cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/beacon-chain-mock" "./mocks/beacon-chain")

start beacon-mock "$BIN_DIR/beacon-chain-mock" -addr "$MOCK_ADDR" -seconds-per-slot 1 \
  -head-epoch "$HEAD_EPOCH" -anchor-epoch "$ANCHOR_EPOCH" -finalized-epoch "$FINALIZED_EPOCH" -validators 100000
start bench-sink "$BIN_DIR/bench-sink" -addr "$SINK_ADDR"
start coordinator "$BIN_DIR/xatu-go" server --config "$SCENARIO_DIR/coordinator.yaml"

wait_http "http://$SINK_ADDR/stats" 30
wait_http "http://$COORDINATOR_METRICS/metrics" 60
wait_http "http://$MOCK_ADDR/eth/v1/node/version" 600

if [[ $FOLLOW_HEAD == true ]]; then
  curl -sf -X POST "http://$MOCK_ADDR/mock/finalized?epoch=$FOLLOW_START_EPOCH" >/dev/null
  set_locations "$FOLLOW_START_EPOCH" "$TO_EPOCH"
else
  curl -sf -X POST "http://$MOCK_ADDR/mock/finalized?epoch=$FINALIZED_EPOCH" >/dev/null
  set_locations "$FINALIZED_EPOCH" "$TO_EPOCH"
fi
curl -sf -X POST "http://$SINK_ADDR/reset" >/dev/null
