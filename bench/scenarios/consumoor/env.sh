HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../../.." && pwd)"
STATE=/tmp/bench/consumoor
PRODUCER="$STATE/consumoor-producer"
METRICS="http://127.0.0.1:19100/metrics"
TOPIC_PREFIX=bench-consumoor-load-
GROUP_PREFIX=bench-consumoor
EVENTS="${CONSUMOOR_BENCH_EVENTS:-7000000}"
BACKLOG="${CONSUMOOR_BENCH_BACKLOG:-$EVENTS}"
CORPUS="$STATE/corpus-uniform-$EVENTS.bin"
mkdir -p "$STATE"

ch() { docker exec -i xatu-clickhouse-01 clickhouse client "$@"; }

stop_blocker() {
  [ -f "$STATE/block.pid" ] || return 0
  local pid
  pid=$(cat "$STATE/block.pid")
  kill "$pid" 2>/dev/null || true
  for _ in $(seq 1 300); do
    kill -0 "$pid" 2>/dev/null || break
    sleep 0.1
  done
  rm -f "$STATE/block.pid"
}

container_cpu_usec() {
  local total=0 id cg
  for c in "$@"; do
    id=$(docker inspect -f '{{.Id}}' "$c")
    cg=$(find /sys/fs/cgroup -maxdepth 4 -type d -name "docker-$id.scope" -print -quit)
    total=$((total + $(awk '/^usage_usec/ {print $2}' "$cg/cpu.stat")))
  done
  echo "$total"
}

metric_sum() {
  curl -sf "$METRICS" | awk -v m="$1" 'index($1, m "{") == 1 || $1 == m {s += $2} END {printf "%d", s}'
}
