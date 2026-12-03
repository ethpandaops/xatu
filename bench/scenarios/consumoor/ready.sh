#!/usr/bin/env bash
source "$(dirname "$0")/env.sh"
curl -sf "$METRICS" >/dev/null
