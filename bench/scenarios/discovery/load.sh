#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
SECS=${1:-60}
RATE=${2:-}
[[ -n "$RATE" ]] && RATE=$(printf "%.0f" "$RATE")

count() {
  psql_q -c "SELECT
    (SELECT count(*) FROM node_record WHERE ip4 << '127.76.0.0/14' AND create_time >= '$1' AND create_time < '$2'),
    (SELECT count(*) FROM node_record_execution e JOIN node_record r USING (enr) WHERE r.ip4 << '127.76.0.0/14' AND e.create_time >= '$1' AND e.create_time < '$2'),
    (SELECT count(*) FROM node_record_consensus c JOIN node_record r USING (enr) WHERE r.ip4 << '127.76.0.0/14' AND c.create_time >= '$1' AND c.create_time < '$2')"
}

metric() {
  curl -sf "http://$METRICS_ADDR/metrics" | awk -v m="$1" '$1 ~ "^"m {s += $2} END {printf "%d", s}'
}

if [[ -n "$RATE" ]]; then
  if ! curl -sf "http://$NET_B_CONTROL/stats" | grep -q '"bridged":true'; then
    curl -sf "http://$NET_B_CONTROL/bridge?k=4&peer=$NET_A_CONTROL" > /dev/null
    until curl -sf "http://$NET_B_CONTROL/stats" | grep -q '"bridged":true'; do sleep 1; done
    sleep "$BRIDGE_SETTLE"
  fi
  T0=$(psql_q -c "SELECT now()")
  M0=$(date +%s%3N)
  D0=$(metric xatu_discovery_discovered_node_records_total)
  X0=$(metric xatu_discovery_dialed_node_records_total)
  C0=$(curl -sf "http://$NET_B_CONTROL/stats" | python3 -c 'import json,sys; print(json.load(sys.stdin)["churned"])')
  curl -sf "http://$NET_B_CONTROL/churn?rate=$RATE&order=oldest" > /dev/null
  sleep "$SECS"
  curl -sf "http://$NET_B_CONTROL/churn?rate=0" > /dev/null
  M1=$(date +%s%3N)
  D1=$(metric xatu_discovery_discovered_node_records_total)
  X1=$(metric xatu_discovery_dialed_node_records_total)
  T1=$(psql_q -c "SELECT now()")
  sleep "$FIND_GRACE"
  T2=$(psql_q -c "SELECT now()")
  C1=$(curl -sf "http://$NET_B_CONTROL/stats" | python3 -c 'import json,sys; print(json.load(sys.stdin)["churned"])')
  CREATED=$(mktemp)
  curl -sf "http://$NET_B_CONTROL/created?since=$M0&until=$M1" > "$CREATED"
  FOUND=$(mktemp)
  {
    echo "CREATE TEMP TABLE created (node_id text, at_ms bigint);"
    echo "COPY created FROM STDIN;"
    cat "$CREATED"
    echo '\.'
    echo "COPY (SELECT c.node_id, c.at_ms, (EXTRACT(EPOCH FROM min(r.create_time)) * 1000)::bigint
      FROM created c LEFT JOIN node_record r ON r.node_id = c.node_id AND r.create_time < '$T2'
      GROUP BY c.node_id, c.at_ms) TO STDOUT;"
  } | psql_q > "$FOUND"
  IFS='|' read -r RECORDS EXECUTION CONSENSUS <<< "$(count "$T0" "$T1")"
  python3 - "$FOUND" "$SECS" "$RATE" "$((C1 - C0))" "$RECORDS" "$EXECUTION" "$CONSENSUS" "$NET_B_NODES" "$FIND_GRACE" "$((D1 - D0))" "$((X1 - X0))" <<'PY'
import json, sys
path = sys.argv[1]
secs, rate = int(sys.argv[2]), float(sys.argv[3])
churned, records, execution, consensus, nodes, grace, discovered, dialed = (int(x) for x in sys.argv[4:])
rows = [line.rstrip("\n").split("\t") for line in open(path) if line.strip()]
created = len(rows)
lat = sorted(int(f) - int(a) for _, a, f in rows if f != r"\N")
found = len(lat)
ratio = found / created if created else 0.0
pct = lambda q: lat[min(len(lat) - 1, int(q * len(lat)))] if lat else None
print(json.dumps({
    "events": found,
    "throughput_eps": round(rate * ratio, 3),
    "offered_rate": rate,
    "created": created,
    "created_per_s": round(created / secs, 3),
    "found": found,
    "found_ratio": round(ratio, 4),
    "new_records_per_s": round(records / secs, 3),
    "status_checks_per_s": round((execution + consensus) / secs, 3),
    "execution_statuses_per_s": round(execution / secs, 3),
    "consensus_statuses_per_s": round(consensus / secs, 3),
    "mock_rotations_per_s": round(churned / secs, 3),
    "discovered_records_per_s": round(discovered / secs, 3),
    "dialed_records_per_s": round(dialed / secs, 3),
    "latency_ms": {"p50": pct(0.50), "p95": pct(0.95), "p99": pct(0.99)},
    "notes": (
        f"offered = {rate:g} network-B nodes/s restarted with new identities (oldest first, {nodes} nodes, so each identity "
        f"lives {nodes / rate if rate else 0:.0f}s) for {secs}s; found = identities created in the window whose node record "
        f"reached the coordinator within {grace}s after churn stopped ({found}/{created}); throughput_eps = offered x found/created. "
        f"latency = node record create_time minus identity creation. new_records_per_s counts every new node_record row "
        f"(both discv4 enode and discv5 enr strings); discovered/dialed_records_per_s are the component's own xatu_discovery_discovered_node_records_total and xatu_discovery_dialed_node_records_total rates; status_checks_per_s = new execution + consensus status rows, over the {secs}s window."
    ),
}))
PY
  rm -f "$CREATED" "$FOUND"
  exit 0
fi

T0=$(psql_q -c "SELECT now()")
curl -sf "http://$NET_B_CONTROL/bridge?k=4&peer=$NET_A_CONTROL" > /dev/null
curl -sf "http://$NET_B_CONTROL/churn?rate=$CHURN_RATE&order=oldest" > /dev/null
sleep "$SECS"
curl -sf "http://$NET_B_CONTROL/churn?rate=0" > /dev/null
T1=$(psql_q -c "SELECT now()")
sleep 2

IFS='|' read -r RECORDS EXECUTION CONSENSUS <<< "$(count "$T0" "$T1")"
TOTAL=$((RECORDS + EXECUTION + CONSENSUS))
python3 - "$TOTAL" "$SECS" "$RECORDS" "$EXECUTION" "$CONSENSUS" "$CHURN_RATE" "$NET_B_NODES" <<'PY'
import json, sys
total, secs, records, execution, consensus, churn, nodes = (int(x) for x in sys.argv[1:])
print(json.dumps({
    "events": total,
    "throughput_eps": round(total / secs, 3),
    "notes": (
        f"events = new node records stored by the Go coordinator ({records}, {records / secs:.2f}/s) "
        f"+ execution statuses ({execution}, {execution / secs:.2f}/s) + consensus statuses ({consensus}, {consensus / secs:.2f}/s) "
        f"over {secs}s, read from Postgres. Load: a {nodes}-node discv4/discv5 island is bridged into the crawled "
        f"idle network at t=0 and {churn} of its nodes per second restart with fresh identities. "
        "Latency is not meaningful for a crawler and is omitted."
    ),
}))
PY
