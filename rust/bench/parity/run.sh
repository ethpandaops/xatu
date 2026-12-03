#!/usr/bin/env bash
# Compares `xatu run` between Go and Rust. Each implementation runs server,
# cannon, sentry, relay-monitor and discovery in one process against the
# scenario mocks, into its own fresh database that `xatu run` migrates itself.
# The service configs are the scenario configs without outputs, names,
# coordinators or metrics addresses, so `xatu run`'s defaults fill them in.
# Then the resulting ClickHouse state and the metrics families are compared.
# Usage: run.sh <go-binary> <rust-binary>
set -euo pipefail
GO="$1"
RUST="$2"
HERE="$(cd "$(dirname "$0")" && pwd)"
SCENARIOS="$HERE/../scenarios"
REPO_ROOT="$(cd "$HERE/../../.." && pwd)"
OUT="${OUT:-/tmp/bench/parity/run}"
RUN_SECONDS="${RUN_SECONDS:-120}"
TARGET_EPOCH="${TARGET_EPOCH:-2588}"
METRICS=127.0.0.1:29299
mkdir -p "$OUT" /tmp/bin

ch() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }

pids=()
mock() {
  local name=$1; shift
  "$@" >"$OUT/$name.log" 2>&1 &
  pids+=($!)
}
cleanup() { kill "${pids[@]}" 2>/dev/null || true; }
trap cleanup EXIT

source "$SCENARIOS/discovery/env.sh"
if [ -z "${COMPARE_ONLY:-}" ]; then
  (cd "$REPO_ROOT/rust/bench" && go build -o /tmp/bin/beacon-chain-mock ./mocks/beacon-chain && go build -o /tmp/bin/beacon-sse-mock ./mocks/beacon-sse \
    && go build -o /tmp/bin/mev-relay-mock ./mocks/mev-relay && go build -o /tmp/bin/discv-net ./mocks/discv-net)
  mock beacon-chain /tmp/bin/beacon-chain-mock -addr 127.0.0.1:19132 -seconds-per-slot 1 -head-epoch 2600 -anchor-epoch 1000 -finalized-epoch 2590 -validators 100000
  mock beacon-sse /tmp/bin/beacon-sse-mock -addr 127.0.0.1:25052
  mock mev-relay /tmp/bin/mev-relay-mock -seconds-per-slot 1 -bids 100 -relays 26101,26102,26103,26104,26105,26106,26107 -beacon-port 26110
  GOGC=50 mock discv-net /tmp/bin/discv-net "${NET_A_ARGS[@]}"
  for url in http://127.0.0.1:19132/eth/v1/node/version http://127.0.0.1:25052/control http://127.0.0.1:26110/mock/stats; do
    for _ in $(seq 1 600); do curl -sf -o /dev/null "$url" && break; sleep 1; done
  done
  for _ in $(seq 1 300); do grep -q "nodes up" "$OUT/discv-net.log" && break; sleep 1; done
  curl -sf -X POST "http://127.0.0.1:19132/mock/finalized?epoch=2590" >/dev/null
  curl -sf -X POST http://127.0.0.1:25052/control -d '{"rates":{"attestation":20,"single_attestation":40,"contribution_and_proof":2,"head":1,"block":1,"block_gossip":1,"blob_sidecar":2,"voluntary_exit":0,"chain_reorg":0,"finalized_checkpoint":0}}' >/dev/null
fi

config() {
  python3 - "$SCENARIOS" "$1" "$TARGET_EPOCH" "$METRICS" >"$OUT/$1.yaml" <<'PY'
import re, sys, yaml
scenarios, db, target, metrics = sys.argv[1:]
def load(name):
    text = re.sub(r"\$\{[A-Z_]+:-([^}]*)\}", r"\1", open(f"{scenarios}/{name}/config.yaml").read())
    c = yaml.safe_load(text)
    for k in ("outputs", "name", "coordinator", "metricsAddr", "logging"):
        c.pop(k, None)
    return c
cannon = load("cannon")
for d in cannon["derivers"]["consensus"].values():
    if "iterator" in d:
        d["iterator"]["backfill"]["toEpoch"] = int(target)
discovery = load("discovery")
discovery["p2p"]["config"]["networkIds"] = [1]
relay = load("relay-monitor")
relay.pop("coordinator", None)
yaml.safe_dump({
    "logging": "info",
    "metricsAddr": metrics,
    "clickhouse": {"dsn": f"clickhouse://localhost:9000/{db}", "insertSettings": {"insert_quorum": 0}},
    "services": [
        {"name": "run-server", "type": "server", "config": {"addr": "127.0.0.1:18080"}},
        {"name": "run-cannon", "type": "cannon", "config": cannon},
        {"name": "run-sentry", "type": "sentry", "config": load("sentry")},
        {"name": "run-relay-monitor", "type": "relay-monitor", "config": relay},
        {"name": "run-discovery", "type": "discovery", "config": discovery},
    ],
}, sys.stdout, sort_keys=False)
PY
}

run() {
  local bin=$1 db=$2 name=$3
  ch --query "DROP DATABASE IF EXISTS $db ON CLUSTER '{cluster}' SYNC" >/dev/null
  config "$db"
  "$bin" run --config "$OUT/$db.yaml" >"$OUT/$name.log" 2>&1 &
  local pid=$!
  for _ in $(seq 1 300); do curl -sf -o /dev/null "http://$METRICS/metrics" && break; sleep 1; done
  sleep "$RUN_SECONDS"
  curl -sf "http://$METRICS/metrics" >"$OUT/$name.metrics" || true
  kill -INT "$pid"
  wait "$pid" && echo "$name: exit 0" || echo "$name: exit $?"
}

if [ -z "${COMPARE_ONLY:-}" ]; then
  run "$GO" run_go go
  run "$RUST" run_rust rust
fi

families() { grep -v '^#' "$1" | sed -E 's/[{ ].*//; s/_(bucket|sum|count)$//' | grep -E '^(xatu|grpc)_' | sort -u || true; }
families "$OUT/go.metrics" >"$OUT/go.families"
families "$OUT/rust.metrics" >"$OUT/rust.families"

tables() {
  ch --query "SELECT name FROM system.tables WHERE database = '$1' AND engine = 'Distributed' ORDER BY name" | while read -r t; do
    n=$(ch --query "SELECT count() FROM $1.\`$t\`" </dev/null)
    if [ "$n" -gt 0 ]; then printf '%s\t%s\n' "$t" "$n"; fi
  done
}
tables run_go >"$OUT/go.tables"
tables run_rust >"$OUT/rust.tables"

shape() {
  local db=$1
  cut -f1 "$OUT/go.tables" | while read -r t; do
    printf '%s\t%s\n' "$t" "$(ch --query "SELECT groupUniqArray(meta_client_name), arraySort(groupUniqArray(multiIf(meta_client_clock_drift IS NULL, 'null', meta_client_clock_drift = 0, 'zero', 'set'))) FROM $db.\`$t\`" </dev/null 2>/dev/null | tr '\t' ' ')"
  done
}
shape run_go >"$OUT/go.shape"
shape run_rust >"$OUT/rust.shape"

canonical() {
  ch --query "SELECT slot, block_root, proposer_index, parent_root, state_root, meta_network_name FROM $1.canonical_beacon_block ORDER BY slot FORMAT TSV"
}
canonical run_go >"$OUT/go.canonical"
canonical run_rust >"$OUT/rust.canonical"

state() {
  echo "cannon_location: $(ch --query "SELECT count() FROM $1.cannon_location FINAL")"
  echo "discovery_node_record: $(ch --query "SELECT count(), countIf(last_connect_time > 0) FROM $1.discovery_node_record FINAL" | tr '\t' ' ')"
  echo "schema_migrations_xatu: $(ch --query "SELECT max(version) FROM $1.schema_migrations_xatu")"
}
echo "## go";   state run_go;   echo "tables with rows: $(wc -l <"$OUT/go.tables")"
echo "## rust"; state run_rust; echo "tables with rows: $(wc -l <"$OUT/rust.tables")"

status=0
for f in families shape canonical; do
  if diff -u "$OUT/go.$f" "$OUT/rust.$f" >"$OUT/$f.diff"; then
    echo "$f: identical ($(wc -l <"$OUT/go.$f") lines)"
  else
    echo "$f: DIFFERENT (see $OUT/$f.diff)"
    status=1
  fi
done
join -t $'\t' -a1 -a2 -e 0 -o 0,1.2,2.2 "$OUT/go.tables" "$OUT/rust.tables" | column -t -N table,go_rows,rust_rows
python3 - "$OUT/go.log" "$OUT/rust.log" <<'PY'
import json, sys
def lines(path):
    out = {}
    for line in open(path):
        try:
            d = json.loads(line)
        except ValueError:
            continue
        out.setdefault((d.get("service", "-"), d.get("msg")), set()).update(set(d) - {"time", "msg"})
    return out
go, rust = lines(sys.argv[1]), lines(sys.argv[2])
both = set(go) & set(rust)
print(f"log messages: go {len(go)}, rust {len(rust)}, both {len(both)}, same fields {sum(go[k] == rust[k] for k in both)}")
for k in sorted(both, key=str):
    if go[k] != rust[k]:
        print(f"  fields differ {k}: go-only {sorted(go[k] - rust[k])} rust-only {sorted(rust[k] - go[k])}")
for k in sorted(set(go) - set(rust), key=str):
    print(f"  go only {k}")
for k in sorted(set(rust) - set(go), key=str):
    print(f"  rust only {k}")
PY
exit $status
