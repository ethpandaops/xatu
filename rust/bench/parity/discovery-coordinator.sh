#!/usr/bin/env bash
# Compares discovery's `coordinator.type: clickhouse` between Go and Rust
# against the discovery scenario's network A (300 nodes, 30 RLPx and 30 libp2p
# responders, execution network id 1). Each implementation runs from an empty
# database with the xatu schema applied, a static p2p config with
# `networkIds: [1]` and a network override, and a clickhouse output to the same
# database. Then the discovery_node_record table and the node_record_execution
# and node_record_consensus rows are compared.
# Go uses the native protocol; RS_DSN sets Rust's server (default
# clickhouse://localhost:9000, or http://localhost:8123 for the HTTP interface).
# Usage: discovery-coordinator.sh <go-binary> <rust-binary>
set -euo pipefail
GO="$1"
RUST="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/../scenarios/discovery/env.sh"
OUT="${OUT:-/tmp/bench/parity/discovery-coordinator}"
RUN_SECONDS="${RUN_SECONDS:-120}"
RS_DSN="${RS_DSN:-clickhouse://localhost:9000}"
mkdir -p "$OUT" "$RUN_DIR"

ch() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }

(cd "$REPO_ROOT/rust/bench" && go build -o "$BIN_DIR/discv-net" ./mocks/discv-net)
stop_pid "$RUN_DIR/net-a.pid"
GOGC=50 "$BIN_DIR/discv-net" "${NET_A_ARGS[@]}" >"$RUN_DIR/net-a.log" 2>&1 &
echo $! >"$RUN_DIR/net-a.pid"
for _ in $(seq 1 300); do grep -q "nodes up" "$RUN_DIR/net-a.log" && break; sleep 1; done
sleep 5

config() {
  python3 - "$SCENARIO_DIR/config.yaml" "$1" "$2" >"$OUT/$1.yaml" <<'PY'
import sys, yaml
c = yaml.safe_load(open(sys.argv[1]))
dsn = f"{sys.argv[3]}/{sys.argv[2]}"
c["metricsAddr"] = "127.0.0.1:27192"
c["coordinator"] = {"type": "clickhouse", "clickhouse": {"dsn": dsn},
                    "concurrentExecutionPeers": 500, "concurrentConsensusPeers": 200}
c["outputs"] = [{"name": "clickhouse", "type": "clickhouse", "shippingMethod": "async",
                 "config": {"dsn": dsn, "metricsSubsystem": "discovery",
                            "defaults": {"insertSettings": {"insert_quorum": 0}}}}]
c["p2p"]["ethereum"]["networkOverride"] = "parity-net"
c["p2p"]["config"]["networkIds"] = [1]
yaml.safe_dump(c, sys.stdout)
PY
}

for db in disc_coord_go disc_coord_rust; do
  ch --query "DROP DATABASE IF EXISTS $db ON CLUSTER '{cluster}' SYNC" >/dev/null
  "$RUST" migrate clickhouse --dsn "clickhouse://localhost:9000/$db" 2>/dev/null
done
config disc_coord_go clickhouse://localhost:9000
config disc_coord_rust "$RS_DSN"

run() {
  local bin=$1 db=$2 name=$3
  "$bin" discovery --config "$OUT/$db.yaml" >"$OUT/$name.log" 2>&1 &
  local pid=$!
  sleep "$RUN_SECONDS"
  kill -INT "$pid"
  wait "$pid" || true
}

run "$GO" disc_coord_go go
run "$RUST" disc_coord_rust rust

summary() {
  local db=$1
  echo "records: $(ch --query "SELECT count(), countIf(consensus = 1), countIf(consensus = 0) FROM $db.discovery_node_record FINAL" | tr '\t' ' ') (total, consensus, execution)"
  echo "connected: $(ch --query "SELECT countIf(consensus = 1), countIf(consensus = 0) FROM $db.discovery_node_record FINAL WHERE last_connect_time > 0" | tr '\t' ' ') (consensus, execution)"
  echo "dialed: $(ch --query "SELECT count() FROM $db.discovery_node_record FINAL WHERE dial_attempts > 0 OR last_connect_time > 0")"
  echo "node_record_execution: $(ch --query "SELECT count(), uniqExact(enr) FROM $db.node_record_execution" | tr '\t' ' ') (rows, records)"
  echo "node_record_consensus: $(ch --query "SELECT count(), uniqExact(enr) FROM $db.node_record_consensus" | tr '\t' ' ') (rows, records)"
}

for db in disc_coord_go disc_coord_rust; do
  ch --query "SHOW CREATE TABLE $db.discovery_node_record" --format TSVRaw | sed "s/$db/DB/" >"$OUT/$db.table"
  ch --query "SELECT enr, consensus FROM $db.discovery_node_record FINAL ORDER BY enr" >"$OUT/$db.records"
  ch --query "SELECT enr, consensus FROM $db.discovery_node_record FINAL WHERE last_connect_time > 0 ORDER BY enr" >"$OUT/$db.connected"
  ch --query "SELECT DISTINCT enr, meta_network_name, fork_id_hash, fork_id_next, protocol_version, capabilities, genesis, meta_client_name, meta_client_implementation, meta_client_clock_drift FROM $db.node_record_execution ORDER BY enr" >"$OUT/$db.execution"
  ch --query "SELECT DISTINCT enr, meta_network_name, fork_digest, finalized_epoch, meta_client_name, meta_client_implementation, meta_client_clock_drift FROM $db.node_record_consensus ORDER BY enr" >"$OUT/$db.consensus"
done

status=0
echo "## go";   summary disc_coord_go
echo "## rust"; summary disc_coord_rust
for f in table records connected execution consensus; do
  if diff -q "$OUT/disc_coord_go.$f" "$OUT/disc_coord_rust.$f" >/dev/null; then
    echo "$f: identical ($(wc -l <"$OUT/disc_coord_go.$f") lines)"
  else
    echo "$f: DIFFERENT ($(wc -l <"$OUT/disc_coord_go.$f") go, $(wc -l <"$OUT/disc_coord_rust.$f") rust lines; diff $OUT/disc_coord_go.$f $OUT/disc_coord_rust.$f)"
    status=1
  fi
done
for f in execution consensus; do
  common=$(join -t $'\t' <(cut -f1 "$OUT/disc_coord_go.$f" | sort -u) <(cut -f1 "$OUT/disc_coord_rust.$f" | sort -u) | wc -l)
  same=$(comm -12 "$OUT/disc_coord_go.$f" "$OUT/disc_coord_rust.$f" | cut -f1 | sort -u | wc -l)
  echo "$f: $same of $common records both found have identical rows"
  [ "$same" -eq "$common" ] || status=1
done
head -1 "$OUT/disc_coord_go.execution"

stop_pid "$RUN_DIR/net-a.pid"
exit $status
