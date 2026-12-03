#!/usr/bin/env bash
source "$(dirname "$0")/common.sh"
curl -sf -o /dev/null "$METRICS_URL" && (exec 3<>/dev/tcp/127.0.0.1/19100) 2>/dev/null
