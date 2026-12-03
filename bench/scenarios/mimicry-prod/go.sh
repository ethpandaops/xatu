#!/usr/bin/env bash
exec "${XATU_GO_BIN:-/tmp/bin/xatu-go}" mimicry "${@:2}"
