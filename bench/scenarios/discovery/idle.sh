#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
curl -sf "http://$NET_A_CONTROL/churn?rate=0" > /dev/null
curl -sf "http://$NET_B_CONTROL/churn?rate=0" > /dev/null
