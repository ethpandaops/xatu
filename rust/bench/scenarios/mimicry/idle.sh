#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/common.sh"
curl -sf -XPOST "$MOCK_CONTROL/rate?tps=$IDLE_TPS" > /dev/null
