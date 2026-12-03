#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/env.sh"
DURATION="${1:-60}"
RATE="${2:-}"

now() { date +%s.%N; }
ticks() { awk '{sub(/.*\) /, ""); print $12 + $13}' "/proc/$1/stat"; }
consumed() { metric_sum xatu_consumoor_messages_consumed_total; }
rows() { metric_sum xatu_consumoor_rows_written_total; }
lag() { "$PRODUCER" -mode lag -topic "$TOPIC_PREFIX" -group-prefix "$GROUP_PREFIX" "$@"; }
CH=(xatu-clickhouse-01 xatu-clickhouse-02)
ZK=(xatu-clickhouse-zookeeper-01 xatu-clickhouse-zookeeper-02 xatu-clickhouse-zookeeper-03)

pid=$(pgrep -n -f "consumoor --config config.yaml")

if [ -n "$RATE" ]; then
  if [ -f "$STATE/block.pid" ]; then
    kill -USR1 "$(cat "$STATE/block.pid")"
    stop_blocker
    sleep 5
  fi
  lag0=$(lag -trim)
  c0=$(consumed) r0=$(rows) t0=$(ticks "$pid")
  ch0=$(container_cpu_usec "${CH[@]}") zk0=$(container_cpu_usec "${ZK[@]}") k0=$(container_cpu_usec xatu-kafka)
  since=$(date -u +'%F %T')
  start=$(now)
  (sleep "$(echo "$DURATION / 2" | bc)"; lag >"$STATE/lag-mid") &
  "$PRODUCER" -mode rate -in "$CORPUS" -state "$STATE/corpus.pos" -rate "$RATE" -seconds "$DURATION" >"$STATE/rate.json" 2>"$STATE/rate.log"
  wait
  stop=$(now)
  c1=$(consumed) r1=$(rows) t1=$(ticks "$pid")
  ch1=$(container_cpu_usec "${CH[@]}") zk1=$(container_cpu_usec "${ZK[@]}") k1=$(container_cpu_usec xatu-kafka)
  lag1=$(lag -trim)
  lagmid=$(cat "$STATE/lag-mid")

  active=$(echo "$stop - $start" | bc)
  pct() { echo "scale=1; $1 / $active" | bc; }
  ch -q "SYSTEM FLUSH LOGS" >/dev/null
  read -r inserts ins_p50 ins_p99 < <(ch -q "SELECT count(), round(quantile(0.5)(query_duration_ms)), round(quantile(0.99)(query_duration_ms)) FROM system.query_log WHERE type = 'QueryFinish' AND query_kind = 'Insert' AND event_time >= '$since' AND user = 'default' AND query NOT LIKE '%system.%' FORMAT TSV")
  produced=$(sed -n 's/.*"produced_eps":\([0-9.]*\).*/\1/p' "$STATE/rate.json")
  events=$((c1 - c0))
  printf '{"offered_eps": %s, "produced_eps": %s, "events": %d, "throughput_eps": %s, "rows": %d, "throughput_rows_per_s": %s, "window_cpu_pct": %s, "lag_start": %d, "lag_mid": %d, "lag_end": %d, "lag_growth": %d, "clickhouse_cpu_pct": %s, "zookeeper_cpu_pct": %s, "kafka_cpu_pct": %s, "inserts": %d, "insert_ms_p50": %s, "insert_ms_p99": %s, "notes": "steady %s events/s of the pre-encoded JSON corpus into 14 topics x 4 partitions for %.1fs (producer achieved %s/s); consumer lag %d -> %d -> %d (start, mid, end); ClickHouse %s%% CPU (2 nodes), ZooKeeper %s%%, Kafka %s%%, %d inserts p50/p99 %s/%s ms"}\n' \
    "$RATE" "$produced" "$events" "$(echo "scale=1; $events / $active" | bc)" "$((r1 - r0))" "$(echo "scale=1; ($r1 - $r0) / $active" | bc)" \
    "$(echo "scale=1; ($t1 - $t0) * 100 / $(getconf CLK_TCK) / $active" | bc)" \
    "$lag0" "$lagmid" "$lag1" "$((lag1 - lag0))" \
    "$(pct "($ch1 - $ch0) / 10000")" "$(pct "($zk1 - $zk0) / 10000")" "$(pct "($k1 - $k0) / 10000")" \
    "$inserts" "$ins_p50" "$ins_p99" \
    "$RATE" "$active" "$produced" "$lag0" "$lagmid" "$lag1" \
    "$(pct "($ch1 - $ch0) / 10000")" "$(pct "($zk1 - $zk0) / 10000")" "$(pct "($k1 - $k0) / 10000")" "$inserts" "$ins_p50" "$ins_p99"
  exit 0
fi

backlog=$("$PRODUCER" -mode backlog -topic "$TOPIC_PREFIX")
idle_consumed=$(consumed)

release=$(now)
stop_blocker

for _ in $(seq 1 600); do
  [ "$(consumed)" -gt "$idle_consumed" ] && break
  sleep 0.1
done

start=$(now)
c0=$(consumed)
r0=$(rows)
t0=$(ticks "$pid")
end=$(echo "$start + $DURATION" | bc)
drained=""
while :; do
  left=$(echo "$end - $(now)" | bc)
  [ "$(echo "$left <= 0" | bc)" = 1 ] && break
  sleep "$(echo "if ($left < 1) $left else 1" | bc)"
  c=$(consumed)
  if [ -z "$drained" ] && [ $((c - idle_consumed)) -ge "$backlog" ]; then
    drained=$(now)
    break
  fi
done
c1=$(consumed)
r1=$(rows)
t1=$(ticks "$pid")
stop=$(now)

active=$(echo "$stop - $start" | bc)
events=$((c1 - c0))
rows=$((r1 - r0))
eps=$(echo "scale=1; $events / $active" | bc)
rps=$(echo "scale=1; $rows / $active" | bc)
cpu=$(echo "scale=1; ($t1 - $t0) * 100 / $(getconf CLK_TCK) / $active" | bc)
rebalance=$(echo "$start - $release" | bc)
remaining=$((backlog - (c1 - idle_consumed)))
printf '{"events": %d, "throughput_eps": %s, "rows": %d, "throughput_rows_per_s": %s, "window_cpu_pct": %s, "idle_consumed": %d, "rebalance_s": %.2f, "backlog_left": %d, "notes": "drain of a %d-event backlog of pre-encoded JSON sentry events spread evenly over 14 beacon_api_eth event topics x 4 partitions, fully produced before the component starts; a blocker held every partition of the per-topic consumer groups until the window and the clock starts at the first consumed message (%.2fs after release); %d events and %d rows (%s rows/s) in %.1fs at %s%% CPU; %d events consumed while idle; %s"}\n' \
  "$events" "$eps" "$rows" "$rps" "$cpu" "$idle_consumed" "$rebalance" "$remaining" \
  "$backlog" "$rebalance" "$events" "$rows" "$rps" "$active" "$cpu" "$idle_consumed" \
  "${drained:+backlog fully drained before the window ended}${drained:-backlog not drained, $remaining events left}"
