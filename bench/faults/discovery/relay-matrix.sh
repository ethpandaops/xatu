#!/usr/bin/env bash
# usage: relay-matrix.sh [go binary] [rust binary]
# Runs invalid-neighbours.sh for both binaries over discv4 and discv5 with the mock peer on a loopback, a LAN and a
# WAN address, and prints one line per combination with the cases each binary exported and whether they match.
# LAN_ADDR defaults to the first private IPv4 address on this host. WAN_ADDR (default 11.0.0.1) must be a public
# address assigned to this host, for example with `sudo ip addr add 11.0.0.1/32 dev lo`.
set -uo pipefail
GO_BIN="${1:-/tmp/bin/xatu-go}"
RUST_BIN="${2:-/tmp/bin/xatu-rust}"
HERE="$(cd "$(dirname "$0")" && pwd)"
LAN_ADDR="${LAN_ADDR:-$(ip -4 -o addr show | awk '{split($4, a, "/"); print a[1]}' | grep -E '^(10\.|172\.(1[6-9]|2[0-9]|3[01])\.|192\.168\.)' | head -1)}"
WAN_ADDR="${WAN_ADDR:-11.0.0.1}"

for proto in v4 v5; do
  for sender in 127.0.0.1 "$LAN_ADDR" "$WAN_ADDR"; do
    go=$(PROTO=$proto SENDER=$sender "$HERE/invalid-neighbours.sh" "$GO_BIN" "$RUST_BIN")
    rust=$(PROTO=$proto SENDER=$sender "$HERE/invalid-neighbours.sh" "$RUST_BIN" "$RUST_BIN")
    python3 - "$proto" "$sender" "$go" "$rust" <<'PY'
import json, sys
proto, sender, go, rust = sys.argv[1], sys.argv[2], json.loads(sys.argv[3]), json.loads(sys.argv[4])
print(json.dumps({
    "proto": proto, "sender": sender, "go": go["exported"], "rust": rust["exported"],
    "same": go["exported"] == rust["exported"],
}))
PY
  done
done
