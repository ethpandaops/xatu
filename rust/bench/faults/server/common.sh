HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$HERE/../../../.." && pwd)"
WORK="${FAULT_WORK:-/tmp/faults/server}"
TOOL="$WORK/faulttool"
GRPC_ADDR=127.0.0.1:19300
METRICS_URL=http://127.0.0.1:19301/metrics
HTTP_INGEST_URL=http://127.0.0.1:19302/v1/events
SINK_ADDR=127.0.0.1:19190
SINK_CTL=http://127.0.0.1:19191
BROKERS=127.0.0.1:9092
DOWNSTREAM_ADDR=127.0.0.1:19310

mkdir -p "$WORK"

impl_bin() {
  case "$1" in
    go) echo "${XATU_GO:-/tmp/bin/xatu-go}" ;;
    rust) echo "${XATU_RUST:-/tmp/bin/xatu-rust}" ;;
    *) echo "unknown implementation $1" >&2; exit 2 ;;
  esac
}

build_tool() {
  if [ ! -x "$TOOL" ] || [ -n "$(find "$HERE/faulttool" -newer "$TOOL" -name '*.go')" ]; then
    (cd "$REPO_ROOT/rust/bench" && go build -o "$TOOL" ./faults/server/faulttool)
  fi
}

ensure_kafka() {
  (cd "$REPO_ROOT" && docker compose up -d --no-build --wait xatu-kafka >/dev/null 2>&1)
}

start_sink() {
  if ! curl -sf -o /dev/null "$SINK_CTL/stats"; then
    "$TOOL" sink -addr "$SINK_ADDR" -ctl "${SINK_CTL#http://}" >"$WORK/sink.log" 2>&1 &
    for _ in $(seq 1 50); do curl -sf -o /dev/null "$SINK_CTL/stats" && break; sleep 0.1; done
  fi
  curl -sf -X POST "$SINK_CTL/reset"
  curl -sf -X POST "$SINK_CTL/mode?down=0"
}

sink_mode() {
  curl -sf -X POST "$SINK_CTL/mode?$1"
}

output_block() {
  local kind="$1" topic="$2" shipping="${3:-sync}"
  case "$kind" in
    kafka)
      cat <<EOF
      - name: kafka
        type: kafka
        shippingMethod: $shipping
        config:
          brokers: $BROKERS
          topic: $topic
          encoding: json
          requiredAcks: leader
          flushFrequency: 5ms
          maxRetries: 3
          maxMessageBytes: 10485760
          maxQueueSize: ${KAFKA_MAX_QUEUE:-500000}
          batchTimeout: 50ms
          maxExportBatchSize: ${KAFKA_BATCH:-2000}
          workers: ${KAFKA_WORKERS:-32}
EOF
      ;;
    http)
      cat <<EOF
      - name: http
        type: http
        shippingMethod: $shipping
        config:
          address: http://$SINK_ADDR/
          maxQueueSize: ${HTTP_MAX_QUEUE:-51200}
          batchTimeout: 50ms
          exportTimeout: ${HTTP_EXPORT_TIMEOUT:-30s}
          maxExportBatchSize: ${HTTP_BATCH:-512}
          workers: ${HTTP_WORKERS:-8}
EOF
      ;;
    xatu)
      cat <<EOF
      - name: xatu
        type: xatu
        shippingMethod: $shipping
        config:
          address: $DOWNSTREAM_ADDR
          maxQueueSize: ${XATU_MAX_QUEUE:-51200}
          batchTimeout: 50ms
          exportTimeout: ${XATU_EXPORT_TIMEOUT:-30s}
          maxExportBatchSize: ${XATU_BATCH:-512}
          workers: ${XATU_WORKERS:-8}
EOF
      ;;
    *) echo "unknown sink $kind" >&2; exit 2 ;;
  esac
}

# start_downstream <run_dir>: a Go server on DOWNSTREAM_ADDR that forwards to the ID sink, for the xatu output.
start_downstream() {
  local dir="$1"
  {
    cat <<EOF
logging: warn
addr: "$DOWNSTREAM_ADDR"
metricsAddr: "127.0.0.1:19311"
ntpServer: time.google.com
persistence:
  enabled: false
store:
  type: memory
geoip:
  enabled: false
services:
  coordinator:
    enabled: false
  eventIngester:
    enabled: true
    clientNameSalt: fault-salt
    outputs:
EOF
    HTTP_WORKERS=16 output_block http "" sync
  } >"$dir/downstream.yaml"
  "$(impl_bin go)" server --config "$dir/downstream.yaml" >>"$dir/downstream.log" 2>&1 &
  DOWNSTREAM_PID=$!
  for _ in $(seq 1 100); do
    (exec 3<>"/dev/tcp/${DOWNSTREAM_ADDR%:*}/${DOWNSTREAM_ADDR#*:}") 2>/dev/null && return 0
    sleep 0.1
  done
  echo "downstream server did not become ready" >&2
  return 1
}

stop_downstream() {
  kill -"${1:-TERM}" "$DOWNSTREAM_PID" 2>/dev/null
  wait "$DOWNSTREAM_PID" 2>/dev/null
}

# write_config <file> <sinks: kafka|http|kafka,http|http,kafka> <topic>
write_config() {
  local file="$1" sinks="$2" topic="$3"
  {
    cat <<EOF
logging: "${SERVER_LOG_LEVEL:-info}"
addr: "$GRPC_ADDR"
metricsAddr: "127.0.0.1:19301"
ntpServer: time.google.com
preStopSleepSeconds: ${PRE_STOP_SLEEP:-0}
EOF
    if [ -n "${MAX_CONNECTION_AGE:-}" ]; then
      cat <<EOF
keepAlive:
  enabled: true
  maxConnectionAge: $MAX_CONNECTION_AGE
  maxConnectionAgeGrace: ${MAX_CONNECTION_AGE_GRACE:-5s}
EOF
    fi
    cat <<EOF
persistence:
  enabled: false
store:
  type: memory
geoip:
  enabled: false
httpIngester:
  enabled: ${HTTP_INGESTER:-false}
  addr: "127.0.0.1:19302"
services:
  coordinator:
    enabled: false
  eventIngester:
    enabled: true
    clientNameSalt: fault-salt
    outputs:
EOF
    local s
    for s in ${sinks//,/ }; do output_block "$s" "$topic" "${SHIPPING:-sync}"; done
  } >"$file"
}

start_server() {
  local impl="$1" config="$2" log="$3"
  "$(impl_bin "$impl")" server --config "$config" >>"$log" 2>&1 &
  SERVER_PID=$!
  for _ in $(seq 1 300); do
    if curl -sf -o /dev/null "$METRICS_URL" && (exec 3<>"/dev/tcp/${GRPC_ADDR%:*}/${GRPC_ADDR#*:}") 2>/dev/null; then
      return 0
    fi
    sleep 0.1
  done
  echo "server did not become ready" >&2
  return 1
}

# stop_server <signal>: sends the signal and waits, sending SIGKILL after STOP_TIMEOUT seconds (default 90, past
# Kubernetes' 30s terminationGracePeriod); sets EXIT_CODE and STOP_SECONDS.
stop_server() {
  local sig="$1" t0 dog
  t0=$(date +%s.%N)
  kill -"$sig" "$SERVER_PID" 2>/dev/null
  (sleep "${STOP_TIMEOUT:-90}" && kill -KILL "$SERVER_PID") >/dev/null 2>&1 &
  dog=$!
  wait "$SERVER_PID" 2>/dev/null
  EXIT_CODE=$?
  pkill -P "$dog" 2>/dev/null
  kill "$dog" 2>/dev/null
  wait "$dog" 2>/dev/null
  STOP_SECONDS=$(python3 -c "import sys; print(round($(date +%s.%N) - $t0, 2))")
}

# processor_metrics: one JSON object with the summed xatu_processor counters and gRPC handled codes.
processor_metrics() {
  curl -sf "$METRICS_URL" 2>/dev/null | python3 -c '
import json, re, sys
out = {"dropped": 0, "failed": 0, "exported": 0, "batches": 0, "grpc_codes": {}}
for line in sys.stdin:
    if line.startswith("#"):
        continue
    m = re.match(r"xatu_processor_batch_size_count\{[^}]*\} (\S+)", line)
    if m:
        out["batches"] += int(float(m.group(1)))
        continue
    m = re.match(r"xatu_processor_items_(dropped|failed|exported)_total\{[^}]*\} (\S+)", line)
    if m:
        out[m.group(1)] += int(float(m.group(2)))
        continue
    m = re.match(r"grpc_server_handled_total\{.*grpc_code=\"(\w+)\".*grpc_method=\"CreateEvents\".*\} (\S+)", line) or \
        re.match(r"grpc_server_handled_total\{.*grpc_method=\"CreateEvents\".*grpc_code=\"(\w+)\".*\} (\S+)", line)
    if m and float(m.group(2)) > 0:
        out["grpc_codes"][m.group(1)] = int(float(m.group(2)))
print(json.dumps(out))'
}

add_metrics() {
  python3 -c '
import json, sys
a, b = json.loads(sys.argv[1] or "{}"), json.loads(sys.argv[2] or "{}")
out = {k: a.get(k, 0) + b.get(k, 0) for k in ("dropped", "failed", "exported", "batches")}
codes = dict(a.get("grpc_codes", {}))
for k, v in b.get("grpc_codes", {}).items():
    codes[k] = codes.get(k, 0) + v
out["grpc_codes"] = codes
print(json.dumps(out))' "$1" "$2"
}

kafka_ids() {
  "$TOOL" kafka-ids -brokers "$BROKERS" -topic "$1" -out "$2"
}

sink_ids() {
  curl -sf "$SINK_CTL/ids" >"$1"
}

tally() {
  "$TOOL" tally -log "$1" -prefix "$2" -delivered "$3"
}

# start_load <run_dir> <prefix> <seconds> [extra load flags...]: runs the load generator in the background.
start_load() {
  local dir="$1" prefix="$2" seconds="$3"
  shift 3
  local target=(-grpc "$GRPC_ADDR")
  [ "${LOAD_VIA:-grpc}" = http ] && target=(-http "$HTTP_INGEST_URL")
  "$TOOL" load "${target[@]}" -rate "${RATE:-5000}" -batch "${BATCH:-50}" -workers "${WORKERS:-32}" \
    -timeout "${REQUEST_TIMEOUT:-30s}" -attempts "${ATTEMPTS:-3}" -duration "${seconds}s" -prefix "$prefix" -log "$dir/requests.log" \
    -stop-file "$dir/stop-load" "$@" >"$dir/load.json" 2>"$dir/load.err" &
  LOAD_PID=$!
}

# watch_metrics <run_dir>: every 200ms scrapes the processor metrics into <run_dir>/metrics.last and records the
# server's peak RSS in KiB into <run_dir>/rss.max, until stopped. It follows SERVER_PID through restarts via
# <run_dir>/server.pid.
watch_metrics() {
  local dir="$1"
  echo "$SERVER_PID" >"$dir/server.pid"
  echo 0 >"$dir/rss.max"
  (
    max=0
    while true; do
      m=$(processor_metrics) && [ -n "$m" ] && echo "$m" >"$dir/metrics.last"
      rss=$(ps -o rss= -p "$(cat "$dir/server.pid")" 2>/dev/null | tr -d ' ')
      if [ -n "$rss" ] && [ "$rss" -gt "$max" ]; then
        max=$rss
        echo "$max" >"$dir/rss.max"
      fi
      sleep 0.2
    done
  ) &
  WATCH_PID=$!
}

stop_watch() {
  kill "$WATCH_PID" 2>/dev/null
  wait "$WATCH_PID" 2>/dev/null
}

now_ms() { date +%s%3N; }

# acked_after <run_dir> <ms>: events acknowledged by requests that completed after <ms>.
acked_after() {
  awk -v t="$2" '$3 == "ok" && $5 > t {s += $2} END {print s + 0}' "$1/requests.log"
}

# collect_sink <run_dir> <sink> <prefix> <topic>: writes <run_dir>/<sink>.tally.json.
collect_sink() {
  local dir="$1" sink="$2" prefix="$3" topic="$4"
  case "$sink" in
    kafka) kafka_ids "$topic" "$dir/kafka.ids" 2>>"$dir/collect.err" ;;
    http | xatu) sink_ids "$dir/$sink.ids" ;;
  esac
  tally "$dir/requests.log" "$prefix" "$dir/$sink.ids" >"$dir/$sink.tally.json"
}

# result_json <run_dir> <scenario> <impl> <sinks> [extra json object]: prints the scenario's JSON result line.
result_json() {
  python3 - "$@" <<'PY'
import json, os, sys
d, scenario, impl, sinks = sys.argv[1:5]
extra = json.loads(sys.argv[5]) if len(sys.argv) > 5 and sys.argv[5] else {}
def load(p, default=None):
    try:
        with open(os.path.join(d, p)) as f:
            return json.loads(f.read().strip().splitlines()[-1])
    except Exception:
        return default
out = {"scenario": scenario, "impl": impl, "sinks": sinks, "load": load("load.json", {})}
out["metrics"] = load("metrics.total") or load("metrics.last", {})
per = {}
for s in sinks.split(","):
    per[s] = load(f"{s}.tally.json", {})
out["sink"] = per
lost = sum(v.get("lost_acked", 0) for v in per.values())
dup = sum(v.get("duplicated", 0) for v in per.values())
m = out["metrics"] or {}
out["summary"] = {
    "produced": out["load"].get("offered", 0),
    "acked": out["load"].get("acked", 0),
    "delivered": {s: v.get("delivered_unique", 0) for s, v in per.items()},
    "lost_acked": lost,
    "lost_unacked": {s: v.get("lost_offered", 0) - v.get("lost_acked", 0) for s, v in per.items()},
    "delivered_unacked": {s: v.get("delivered_unacked", 0) for s, v in per.items()},
    "duplicated": dup,
    "metrics_dropped": m.get("dropped", 0),
    "metrics_failed": m.get("failed", 0),
}
try:
    out["peak_rss_mib"] = round(int(open(os.path.join(d, "rss.max")).read()) / 1024, 1)
except Exception:
    pass
out.update(extra)
print(json.dumps(out))
PY
}
