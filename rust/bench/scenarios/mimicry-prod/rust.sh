#!/usr/bin/env bash
exec "${XATU_RUST_BIN:-/tmp/bin/xatu-rust}" mimicry "${@:2}"
