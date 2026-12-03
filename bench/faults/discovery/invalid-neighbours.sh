#!/usr/bin/env bash
# usage: invalid-neighbours.sh <discovery binary> [server binary]
# Runs discovery (discv4 only) against bench/faults/discovery/badpeer, whose Neighbours replies carry one valid node
# and one node whose public key is not on secp256k1, with a Rust server as coordinator (it stores the valid records of
# a batch and counts the ones that fail to parse). Reports which of the two neighbours discovery handed to the
# coordinator. go-ethereum's discv4 drops the invalid one when it decodes the reply.
set -uo pipefail
BIN="$1"
SERVER_BIN="${2:-/tmp/bin/xatu-rust}"
SECS="${SECS:-30}"
HERE="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "$HERE/../../.." && pwd)"
RUN="/tmp/faults/discovery-invalid/$(basename "$BIN")-$(date +%s%N)"
DB="fault_disc_$(date +%s%N)"
COORD=127.0.0.1:27380
COORD_METRICS=127.0.0.1:27390
PEER=127.0.0.1:27360
PSQL=(docker exec -i xatu-postgres psql -q -U user)
mkdir -p "$RUN"

(cd "$REPO_ROOT/bench" && go build -o "$RUN/badpeer" ./faults/discovery/badpeer) || exit 1
(cd "$REPO_ROOT" && docker compose up -d --no-build --wait xatu-postgres >/dev/null 2>&1)
"${PSQL[@]}" -d xatu -c "CREATE DATABASE $DB" >/dev/null
for f in $(ls "$REPO_ROOT"/migrations/postgres/*up.sql | sort); do "${PSQL[@]}" -d "$DB" <"$f" >/dev/null 2>&1; done

"$RUN/badpeer" -addr "$PEER" -out "$RUN/records" >"$RUN/badpeer.log" 2>&1 &
PEER_PID=$!
for _ in $(seq 1 50); do [ -s "$RUN/records" ] && break; sleep 0.1; done
mapfile -t RECORDS <"$RUN/records"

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
    discV4: true
    discV5: false
    restart: 2m
    execution:
      retryAttempts: 1
      dialTimeout: 1s
    bootNodes:
      - ${RECORDS[0]}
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
"${PSQL[@]}" -d "$DB" -A -t -c "select enr from node_record" >"$RUN/stored"
"${PSQL[@]}" -d xatu -c "DROP DATABASE $DB" >/dev/null

python3 - "$RUN" "$BIN" "${RECORDS[1]}" "${RECORDS[2]}" <<'PY'
import json, sys
d, binary, valid, invalid = sys.argv[1:5]
stored = set(l.strip() for l in open(f"{d}/stored") if l.strip())
metrics = dict(l.rsplit(" ", 1) for l in open(f"{d}/metrics").read().splitlines())
log = open(f"{d}/server.log").read()
print(json.dumps({
    "scenario": "discovery-invalid-neighbour", "binary": binary,
    "valid_neighbour_stored": valid in stored,
    "invalid_neighbour_sent": log.count(invalid.split("@")[0][len("enode://"):]) > 0,
    "coordinator_received": float(metrics.get('xatu_server_coordinator_node_records_received_total{sentry_id="unknown"}', 0)),
    "coordinator_invalid": float(metrics.get('xatu_server_coordinator_node_records_invalid_total{sentry_id="unknown"}', 0)),
    "dir": d,
}))
PY
