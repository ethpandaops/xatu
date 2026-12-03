#!/usr/bin/env bash
source "$(dirname "$0")/env.sh"
stop_blocker
[ -x "$PRODUCER" ] && "$PRODUCER" -mode reset -keep-topics -topic "$TOPIC_PREFIX" -group-prefix "$GROUP_PREFIX" >/dev/null 2>&1 || true
