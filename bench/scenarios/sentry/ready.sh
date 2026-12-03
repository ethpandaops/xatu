#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"

events=$(curl -sf "http://$SINK_ADDR/stats" | jq -r '.events // 0')
subs=$(curl -sf "http://$MOCK_ADDR/control" | jq -r '.subscribers.single_attestation // 0')
[ "${events:-0}" -gt 0 ] && [ "${subs:-0}" -gt 0 ]
