#!/usr/bin/env bash
source "$(dirname "${BASH_SOURCE[0]}")/common.sh"

stop_pid replay
stop_pid sink
