#!/usr/bin/env bash
source "$(dirname "$0")/env.sh"
stop_pid "$RUN_DIR/net-b.pid"
stop_pid "$RUN_DIR/net-a.pid"
stop_pid "$RUN_DIR/sink.pid"
stop_pid "$RUN_DIR/coordinator.pid"
