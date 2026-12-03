#!/usr/bin/env bash
source "$(dirname "$0")/common.sh"
[ "$(mock_stat peers_ready 2>/dev/null)" = "$MOCK_PEERS" ]
