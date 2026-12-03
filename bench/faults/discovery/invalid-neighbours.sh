#!/usr/bin/env bash
# usage: invalid-neighbours.sh <discovery binary> [server binary]
# Runs discovery with one protocol (PROTO=v4, the default, or v5) against a mock peer listening on SENDER (default
# 127.0.0.1) that relays one node per relay case (bench/faults/discovery/badpeer for discv4, badpeer5 for discv5), with
# a Rust server (default /tmp/bin/xatu-rust) as coordinator. Prints which cases discovery handed to the coordinator.
# How local SENDER is decides which local addresses a crawler should accept; relay-matrix.sh runs every combination.
set -uo pipefail
BIN="$1"
SERVER_BIN="${2:-/tmp/bin/xatu-rust}"
PROTO="${PROTO:-v4}"
SENDER="${SENDER:-127.0.0.1}"
SECS="${SECS:-30}"
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/../../.." && pwd)"
WORK="${FAULT_WORK:-/tmp/faults/discovery-invalid}"
RUN="$WORK/$(basename "$BIN")-$PROTO-$SENDER-$(date +%s%N)"
DB="fault_disc_$(date +%s%N)"
COORD=127.0.0.1:27380
COORD_METRICS=127.0.0.1:27390
PSQL=(docker exec -i xatu-postgres psql -q -U user)
mkdir -p "$RUN"

case "$PROTO" in
  v4)
    (cd "$REPO_ROOT/bench" && go build -o "$WORK/badpeer" ./faults/discovery/badpeer) || exit 1
    PEER_CMD=("$WORK/badpeer" -addr "$SENDER:27360" -out "$RUN/records")
    DISCV4=true DISCV5=false
    ;;
  v5)
    (cd "$HERE/badpeer5" && CARGO_TARGET_DIR="$WORK/target" cargo build --release -q) || exit 1
    PEER_CMD=("$WORK/target/release/badpeer5" "$SENDER:27360" "$RUN/records")
    DISCV4=false DISCV5=true
    ;;
  *) echo "PROTO must be v4 or v5" >&2; exit 2 ;;
esac

(cd "$REPO_ROOT" && docker compose up -d --no-build --wait xatu-postgres >/dev/null 2>&1)
"${PSQL[@]}" -d xatu -c "CREATE DATABASE $DB" >/dev/null
for f in $(ls "$REPO_ROOT"/migrations/postgres/*up.sql | sort); do "${PSQL[@]}" -d "$DB" <"$f" >/dev/null 2>&1; done

"${PEER_CMD[@]}" >"$RUN/peer.log" 2>&1 &
PEER_PID=$!
for _ in $(seq 1 100); do [ -s "$RUN/records" ] && break; sleep 0.1; done
BOOT="$(awk -F'\t' '$1 == "boot" {print $3}' "$RUN/records")"
[ -n "$BOOT" ] || { echo "mock peer did not start: $(cat "$RUN/peer.log")" >&2; kill "$PEER_PID"; exit 1; }

cat >"$RUN/server.yaml" <<EOF
logging: info
addr: "$COORD"
metricsAddr: "$COORD_METRICS"
ntpServer: 127.0.0.1:1
persistence:
  enabled: true
  driverName: postgres
  connectionString: postgres://user:password@127.0.0.1:5432/$DB?sslmode=disable
  maxIdleConns: 2
  maxOpenConns: 8
store:
  type: memory
geoip:
  enabled: false
services:
  coordinator:
    enabled: true
    nodeRecord:
      batchTimeout: 1s
  eventIngester:
    enabled: false
EOF

cat >"$RUN/discovery.yaml" <<EOF
logging: info
metricsAddr: "127.0.0.1:27391"
coordinator:
  address: $COORD
  tls: false
  batchTimeout: 1s
outputs:
  - name: stdout
    type: stdout
p2p:
  type: static
  ethereum:
    beaconNodeAddress: http://127.0.0.1:1
  config:
    discV4: $DISCV4
    discV5: $DISCV5
    restart: 2m
    execution:
      retryAttempts: 1
      dialTimeout: 1s
    consensus:
      retryAttempts: 1
      dialTimeout: 1s
    bootNodes:
      - $BOOT
EOF

"$SERVER_BIN" server --config "$RUN/server.yaml" >"$RUN/server.log" 2>&1 &
SERVER_PID=$!
for _ in $(seq 1 100); do (exec 3<>"/dev/tcp/${COORD%:*}/${COORD#*:}") 2>/dev/null && break; sleep 0.1; done
"$BIN" discovery --config "$RUN/discovery.yaml" >"$RUN/discovery.log" 2>&1 &
DISC_PID=$!
sleep "$SECS"
kill -TERM "$DISC_PID"
wait "$DISC_PID" 2>/dev/null
sleep 2
curl -sf "http://$COORD_METRICS/metrics" | grep '^xatu_server_coordinator_node_records' >"$RUN/metrics" || true
kill -TERM "$SERVER_PID" "$PEER_PID"
wait "$SERVER_PID" "$PEER_PID" 2>/dev/null
"${PSQL[@]}" -d "$DB" -A -t -c "select node_id from node_record" >"$RUN/stored"
"${PSQL[@]}" -d xatu -c "DROP DATABASE $DB" >/dev/null

python3 - "$RUN" "$BIN" "$PROTO" "$SENDER" <<'PY'
import json, sys
d, binary, proto, sender = sys.argv[1:5]
stored = set(l.strip() for l in open(f"{d}/stored") if l.strip())
metrics = dict(l.rsplit(" ", 1) for l in open(f"{d}/metrics").read().splitlines())
invalid = float(metrics.get('xatu_server_coordinator_node_records_invalid_total{sentry_id="unknown"}', 0))
exported = {}
for line in open(f"{d}/records"):
    name, node_id, _ = line.rstrip("\n").split("\t")
    exported[name] = invalid > 0 if not node_id else node_id in stored
print(json.dumps({
    "scenario": "discovery-relayed-records", "binary": binary, "proto": proto, "sender": sender,
    "exported": sorted(k for k, v in exported.items() if v),
    "dropped": sorted(k for k, v in exported.items() if not v),
    "coordinator_invalid": invalid, "dir": d,
}))
PY
