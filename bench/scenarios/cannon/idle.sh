#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
if [[ $FOLLOW_HEAD != true ]]; then
  curl -sf -X POST "http://$MOCK_ADDR/mock/finalized?epoch=$FINALIZED_EPOCH" >/dev/null
  exit 0
fi
finalized=$(curl -sf "http://$MOCK_ADDR/mock/info" | jq .finalized_epoch)
for _ in $(seq 1 150); do
  [[ $(min_finalized_location) -ge $finalized ]] && exit 0
  sleep 2
done
echo "cannon did not catch up to finalized epoch $finalized within 300s" >&2
