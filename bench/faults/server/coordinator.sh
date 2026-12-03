#!/usr/bin/env bash
# usage: coordinator.sh <go|rust> <sigterm|sigkill|pg-stop|pg-pause>
# Coordinator persistence under faults. A client upserts a cannon location with a strictly increasing epoch and
# creates fresh node records while the server is stopped (SIGTERM or SIGKILL and restart) or Postgres is stopped or
# frozen for PG_OUTAGE seconds. Afterwards the stored cannon location must not be behind the last acknowledged
# upsert, and every acknowledged node record should be in node_record.
set -uo pipefail
source "$(dirname "$0")/common.sh"
IMPL="$1"
MODE="$2"
RUN_SECONDS="${RUN_SECONDS:-20}"
FAULT_AFTER="${FAULT_AFTER:-8}"
PG_OUTAGE="${PG_OUTAGE:-10}"
PSQL=(docker exec -i xatu-postgres psql -q -U user)

RUN="coord-$MODE-$IMPL-$(date +%s%N)"
DIR="$WORK/$RUN"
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
ntpServer: time.google.com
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
      batchTimeout: ${NODE_RECORD_BATCH_TIMEOUT:-1s}
  eventIngester:
    enabled: false
EOF

start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
watch_metrics "$DIR"
"$TOOL" coord -grpc "$GRPC_ADDR" -duration "${RUN_SECONDS}s" -acked "$DIR/node-records.acked" >"$DIR/coord.json" 2>"$DIR/coord.err" &
CLIENT_PID=$!
sleep "$FAULT_AFTER"
EXTRA="{}"
case "$MODE" in
  sigterm)
    stop_server TERM
    EXTRA="{\"exit_code\": $EXIT_CODE, \"shutdown_s\": $STOP_SECONDS}"
    sleep 1
    start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
    ;;
  sigkill)
    stop_server KILL
    sleep 1
    start_server "$IMPL" "$DIR/config.yaml" "$DIR/server.log" || exit 1
    ;;
  pg-stop | pg-pause)
    if [ "$MODE" = pg-stop ]; then docker stop xatu-postgres >/dev/null; else docker pause xatu-postgres >/dev/null; fi
    sleep "$PG_OUTAGE"
    if [ "$MODE" = pg-stop ]; then docker start xatu-postgres >/dev/null; else docker unpause xatu-postgres >/dev/null; fi
    (cd "$REPO_ROOT" && docker compose up -d --no-build --wait xatu-postgres >/dev/null 2>&1)
    ;;
esac
echo "$SERVER_PID" >"$DIR/server.pid"
wait "$CLIENT_PID"
sleep "${SETTLE:-3}"
cp "$DIR/metrics.last" "$DIR/metrics.total"
stop_server TERM
stop_watch
FINAL_EXIT=$EXIT_CODE

"${PSQL[@]}" -d "$DB" -A -t -c "select value from cannon_location where network_id = 'fault'" >"$DIR/cannon.value"
"${PSQL[@]}" -d "$DB" -A -t -c "select enr from node_record" >"$DIR/node-records.stored"
"${PSQL[@]}" -d xatu -c "DROP DATABASE $DB" >/dev/null

python3 - "$DIR" "$MODE" "$IMPL" "$EXTRA" "$FINAL_EXIT" <<'PY'
import json, re, sys
d, mode, impl, extra, final_exit = sys.argv[1:6]
client = json.loads(open(f"{d}/coord.json").read() or "{}")
value = open(f"{d}/cannon.value").read()
m = re.search(r'"finalized_?[eE]poch"\s*:\s*"?(\d+)', value)
stored = int(m.group(1)) if m else None
acked = set(l.strip() for l in open(f"{d}/node-records.acked") if l.strip())
rows = set(l.strip() for l in open(f"{d}/node-records.stored") if l.strip())
try:
    metrics = json.loads(open(f"{d}/metrics.total").read())
except Exception:
    metrics = {}
out = {
    "scenario": f"coordinator-{mode}", "impl": impl, "client": client,
    "cannon_stored_epoch": stored,
    "cannon_behind_acked": (client.get("cannon_last_acked_epoch", 0) - stored) if stored is not None else None,
    "node_records_acked": len(acked), "node_records_stored": len(rows),
    "node_records_lost_acked": len(acked - rows),
    "metrics": metrics, "final_exit_code": int(final_exit), "dir": d,
}
out.update(json.loads(extra))
print(json.dumps(out))
PY
