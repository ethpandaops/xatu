#!/usr/bin/env bash
# usage: invalid-records.sh <go|rust>
# Sends one CreateNodeRecords batch of valid ENRs and enode URLs with one enode URL whose public key is not on
# secp256k1 in the middle, then reports the gRPC result, whether go-ethereum's enode.Parse accepts the bad record,
# and how many of the valid records reached node_record.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
COUNT="${COUNT:-10}"
PSQL=(docker exec -i xatu-postgres psql -q -U user)

DIR="$WORK/invalid-records-$IMPL-$(date +%s%N)"
DB="fault_${IMPL}_$(date +%s%N)"
mkdir -p "$DIR"
build_tool
(cd "$REPO_ROOT" && docker compose up -d --no-build --wait xatu-postgres >/dev/null 2>&1)
"${PSQL[@]}" -d xatu -c "CREATE DATABASE $DB" >/dev/null
for f in $(ls "$REPO_ROOT"/migrations/postgres/*up.sql | sort); do "${PSQL[@]}" -d "$DB" <"$f" >/dev/null 2>&1; done

cat >"$DIR/config.yaml" <<EOF
logging: info
addr: "$GRPC_ADDR"
metricsAddr: "127.0.0.1:19301"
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

start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
"$TOOL" records -grpc "$GRPC_ADDR" -count "$COUNT" -valid "$DIR/valid" >"$DIR/records.json" 2>"$DIR/records.err"
sleep "${SETTLE:-3}"
curl -sf "$METRICS_URL" | grep '^xatu_server_coordinator_node_records' >"$DIR/metrics" || true
stop_server TERM
"${PSQL[@]}" -d "$DB" -A -t -c "select enr from node_record" >"$DIR/stored"
"${PSQL[@]}" -d xatu -c "DROP DATABASE $DB" >/dev/null

python3 - "$DIR" "$IMPL" <<'PY'
import json, sys
d, impl = sys.argv[1:3]
res = json.loads(open(f"{d}/records.json").read() or "{}")
valid = [l.strip() for l in open(f"{d}/valid") if l.strip()]
stored = set(l.strip() for l in open(f"{d}/stored") if l.strip())
metrics = dict(l.rsplit(" ", 1) for l in open(f"{d}/metrics").read().splitlines())
log = open(f"{d}/server.log").read()
print(json.dumps({
    "scenario": "coordinator-invalid-record", "impl": impl,
    "go_enode_parse_error": res.get("go_parse_error"),
    "grpc_code": res.get("grpc_code"), "grpc_message": res.get("grpc_message"),
    "valid_offered": len(valid), "valid_stored": sum(r in stored for r in valid),
    "valid_stored_by_position": "".join("1" if r in stored else "0" for r in valid),
    "invalid_stored": res.get("invalid") in stored,
    "invalid_metric": {k: float(v) for k, v in metrics.items() if "invalid" in k},
    "skip_logged": log.count("Skipping invalid node record"),
    "dir": d,
}))
PY
