# Consumoor Operational Runbook

## Architecture Overview

Consumoor is a Kafka-to-ClickHouse pipeline that reads Ethereum network events from Kafka topics and writes them to ClickHouse tables.

**Data flow:**

```
Kafka topics (kafka.topics regex patterns, re-discovered every topicRefreshInterval)
    |
    v
One rdkafka consumer per topic (group <consumerGroup>-<topic>)
    |
    v
Batcher (outputBatchCount / outputBatchPeriod, up to maxInFlight batches in flight per topic)
    |
    v
Decoder (JSON or Protobuf -> DecoratedEvent)
    |
    v
Router Engine (event name -> target table(s))
    |
    v
Per-table groups (a batch's tables are flushed one after another)
    |
    v
Flatten into a columnar block (one per table per batch)
    |
    v
Adaptive Concurrency Limiter (per-table AIMD, bounded wait queue)
    |
    v
Connection pool (maxConns) -> ClickHouse INSERT
    (native protocol via clickhouse-c-rs, or the HTTP interface for http:// and https:// DSNs)
```

**Key design decisions:**

- **At-least-once delivery.** A batch's offsets are stored only after every message in it has been written (or sent to the DLQ), and per partition they only advance past the oldest unfinished batch. librdkafka commits the stored offsets every `commitInterval` (default 5s), plus a final synchronous commit on shutdown. On crash or rebalance, messages since the last commit are replayed. ClickHouse must tolerate duplicate inserts (e.g. via `ReplacingMergeTree`).
- **Per-topic consumer groups.** Each matched topic gets its own consumer and stream, in consumer group `<consumerGroup>-<topic>` (cooperative-sticky assignment). Instances sharing `consumerGroup` split each topic's partitions between them. Topics that start matching later are picked up by the topic watcher without a restart.
- **Stream-driven batching.** Each topic stream collects up to `outputBatchCount` messages, or whatever arrived within `outputBatchPeriod` of the batch's first message, then writes the batch. Up to `maxInFlight` (default 64) batches per topic are written concurrently; their INSERTs are bounded per table by the adaptive concurrency limiter and overall by the connection pool. There are no independent timer-based flushes and no per-table buffers -- every INSERT comes from a batch.
- **Backpressure propagation.** When all `maxInFlight` slots of a topic are busy (e.g. ClickHouse is slow), the stream pauses its partitions and keeps polling Kafka so it stays in the consumer group, until a slot frees up. Memory is bounded by in-flight batches, not by a buffer.
- **Error classification.** Write errors are classified as permanent (flatten failures, and ClickHouse parse, type-conversion, NULL, out-of-range, setting and syntax errors) or transient (everything else, including network errors, timeouts and unknown tables). Permanent errors reject the batch's messages for that table to the DLQ topic. Transient errors are retried with exponential backoff, first per INSERT and then in place for the failed table.

## Key Metrics

All metrics use the prefix `xatu_consumoor_`.

### Pipeline Metrics

| Metric | Type | Labels | Description | What to watch |
|--------|------|--------|-------------|---------------|
| `messages_consumed_total` | Counter | `topic` | Kafka messages processed by a batch write (replayed messages are counted again) | Should increase steadily; flat = consumption stalled |
| `messages_routed_total` | Counter | `event_name`, `table` | Messages successfully routed to a table | Flat with consumed rising = routing issue |
| `messages_dropped_total` | Counter | `event_name`, `reason` | Messages not routed: `no_flattener` (intentionally unsupported event, acknowledged), `no_route_nack` (no route, including events listed in `disabledEvents` that are not intentionally unsupported; NAK'd and replayed), `filtered` | Any `no_route_nack` = the topic is stuck on that event |
| `messages_rejected_total` | Counter | `reason` | Permanently rejected messages (`decode_error`, `route_rejected`, `write_permanent`, `invalid_event`) | Any increase needs investigation |
| `decode_errors_total` | Counter | `topic` | Failed to decode message payload | Rising = bad data on topic or encoding mismatch |
| `kafka_consumer_lag` | Gauge | `topic`, `partition`, `consumer_group` | Committed-offset lag, polled every `lagPollInterval` | Growing = consumption falling behind |
| `flatten_errors_total` | Counter | `event_name`, `table` | Registered but not incremented by the writer | Use `write_errors_total` and the flatten log lines instead |

### Write Path Metrics

| Metric | Type | Labels | Description | What to watch |
|--------|------|--------|-------------|---------------|
| `rows_written_total` | Counter | `table` | Rows successfully written to ClickHouse | Should increase; flat = writes stalled |
| `write_errors_total` | Counter | `table` | Rows that failed to flatten or insert (counted per row, again on every in-place retry) | Any increase; check logs for permanent vs transient |
| `write_duration_seconds` | Histogram | `table` | Duration of a table flush: flatten, limiter wait, INSERT and its retries | p99 near `queryTimeout` = ClickHouse too slow |
| `batch_size` | Histogram | `table` | Rows per INSERT | Very small batches = inefficient; tune `outputBatchCount` |
| `write_retries_total` | Counter | `operation` | INSERT retries after transient errors (`insert_<table>`) | Rising = ClickHouse flaky |
| `group_retries_total` | Counter | `event_name` | In-place retries of a failed table | Rising = a table keeps failing transiently |
| `adaptive_limiter_limit` | Gauge | `table` | Current concurrent INSERT limit per table | Pinned at `minLimit` = table is slow or failing |
| `adaptive_limiter_queued` | Gauge | `table` | INSERTs waiting for a limiter permit | Sustained high = table is the bottleneck |
| `adaptive_limiter_rejections_total` | Counter | `table` | INSERTs rejected by the limiter | Stays 0: INSERTs over the limit wait for a slot instead |

The `adaptive_limiter_limit` and `adaptive_limiter_queued` gauges are refreshed with the pool metrics, every `poolMetricsInterval`.

### DLQ Metrics

| Metric | Type | Labels | Description | What to watch |
|--------|------|--------|-------------|---------------|
| `dlq_writes_total` | Counter | `reason` | Messages written to DLQ topic | Any increase = messages being rejected |
| `dlq_errors_total` | Counter | `reason` | Failed DLQ writes | Rising = DLQ Kafka connectivity issue |

### Connection Pool Metrics

Refreshed every `clickhouse.writer.poolMetricsInterval` (default 15s; 0 disables them). For `http://` and `https://` DSNs the pool counts request slots rather than TCP connections.

| Metric | Type | Description | What to watch |
|--------|------|-------------|---------------|
| `chgo_pool_acquired_resources` | Gauge | Currently in-use connections | Sustained at `max_resources` = pool exhaustion |
| `chgo_pool_idle_resources` | Gauge | Currently idle connections | 0 with high acquire wait = need more connections |
| `chgo_pool_constructing_resources` | Gauge | Connections being established | Sustained high = ClickHouse slow to accept |
| `chgo_pool_total_resources` | Gauge | Total pool connections | Should stay at or below `maxConns` |
| `chgo_pool_max_resources` | Gauge | Configured `maxConns` | Reference value |
| `chgo_pool_acquire_duration_seconds` | Gauge | Cumulative acquire time | Rising steeply = pool contention |
| `chgo_pool_empty_acquire_wait_time_seconds` | Gauge | Cumulative time spent opening a connection when none was idle | Rising = connections churning or slow to open |
| `chgo_pool_acquire_total` | Counter | Successful pool acquires | |
| `chgo_pool_empty_acquire_total` | Counter | Acquires that found no idle connection and opened one | High ratio to `acquire_total` = connections expiring or being discarded after errors |
| `chgo_pool_canceled_acquire_total` | Counter | Acquire attempts abandoned before getting a connection (timed out or shut down) | Any increase = severe pool exhaustion |

## Common Scenarios

### ClickHouse Down or Slow

**Symptoms:**
- `write_errors_total` increasing
- `rows_written_total` flat
- `write_duration_seconds` p99 increasing (if ClickHouse is slow but reachable)
- `/readyz` on `metricsAddr` returns 503 `not ready`
- Kafka consumer lag growing

**What happens internally:**
1. An INSERT fails with a transient error (connection refused, timeout, etc.). Each attempt is bounded by `queryTimeout`, which the INSERT also carries as `max_execution_time` so ClickHouse ends it at the timeout instead of committing it after its retry started; `KILL QUERY` follows when the user is allowed to run it
2. The INSERT is retried with exponential backoff (default 3 retries, 100ms base delay, 2s max delay; `write_retries_total`). Only network errors, timeouts and retryable ClickHouse codes are retried here; the final failure logs `Failed to send ClickHouse batch`
3. The batch then retries only the failed table in place with exponential backoff (`groupRetryBaseDelay` doubling up to `groupRetryMaxDelay`), logging `Retrying failed tables with backoff`, until it succeeds. While a table is failing, batches take turns: one retries it while the others wait for its outcome, so an outage costs about one failed write per backoff interval per table however many batches are in flight. Messages are NAK'd only on shutdown or after `groupRetryMaxAttempts` when that is set above 0
4. Failing INSERTs shrink the table's adaptive limit; INSERTs over the limit wait for a slot
5. Retrying batches hold their in-flight slots; once all `maxInFlight` slots of a topic are held, the stream pauses its partitions and Kafka consumption for that topic stops. Offsets do not advance past the oldest unfinished batch

**Recovery:**
- Fix ClickHouse (restart, add capacity, resolve disk issues)
- Consumoor auto-recovers once ClickHouse is available -- no restart needed
- Monitor `rows_written_total` resuming
- Expect a burst of writes as the retried batches complete and the paused partitions resume

### Kafka Rebalance Storm

**Symptoms:**
- Kafka consumer lag spikes
- Possible duplicate rows in ClickHouse (at-least-once delivery replays uncommitted offsets)
- Consumoor does not log partition assignments itself; use broker-side consumer group tooling to see membership changes

**Causes:**
- Frequent pod restarts
- Network instability between consumoor and Kafka brokers
- `sessionTimeoutMs` too low for the workload (heartbeats missed)

A slow ClickHouse alone should not cause rebalances: the stream keeps polling Kafka while it waits for write slots, with its partitions paused.

**What happens on a rebalance:**
- Messages from partitions the instance no longer owns are dropped from a batch before it is written
- Batches already being written for a revoked partition still complete, but their offsets can no longer be stored, so the new owner replays them (duplicates)

**Mitigation:**
- Increase `sessionTimeoutMs` (default 30000ms; try 60000ms for heavy workloads). The heartbeat interval is derived as `sessionTimeoutMs / 10` and is not separately configurable
- `rebalanceTimeout` (default 15s) sets how long members have to rejoin; consumoor uses the larger of it and `sessionTimeoutMs`
- Use stable, rolling deployments instead of all-at-once restarts

### OOM / Memory Pressure

**Symptoms:**
- Pod OOMKilled restarts
- Memory usage on the node spiking

**Causes:**
- Each topic stream holds up to `maxInFlight` batches of up to `outputBatchCount` messages, as raw payloads, decoded events and columnar blocks. Worst case per instance is roughly `number_of_topics * maxInFlight * outputBatchCount * avg_event_size`, reached when ClickHouse is slow and every slot is held by a retrying batch
- librdkafka's prefetch queue per consumer, sized from `maxPartitionFetchBytes` and `fetchMaxBytes`
- Large `outputBatchCount` or `maxInFlight` on high-volume topics

**Mitigation:**
- Reduce `maxInFlight`, globally or for the heaviest topics via `topicOverrides`
- Reduce `outputBatchCount` to flush smaller batches
- Reduce `maxPartitionFetchBytes` / `fetchMaxBytes` if many partitions are assigned
- Increase ClickHouse write capacity (more replicas, faster disks)
- Increase pod memory limits if the workload genuinely requires it

### Flatten Failures

**Symptoms:**
- One table's `rows_written_total` stops increasing
- `write_errors_total` for that table climbing
- Logs show `Flatten failed (fail-fast)`, `Skipping invalid event` or `Halting on invalid canonical event (refusing to advance past a gap)` for the table
- Other tables continue writing normally

**Cause:**
- Flattening an event into the table's columns fails (e.g. schema change, nil field, missing column)
- By default (`skipFlattenErrors: false`) one failing event fails the table's whole group in the batch with a permanent error, so every message of that group, including the good ones, is rejected with reason `write_permanent` and logged as `Permanent write error during group flush`
- With `skipFlattenErrors: true` the failing events are skipped (`Skipped unflattenable events`) and the rest are written; if every event fails, the group is rejected as above
- Events the route marks invalid are skipped and rejected individually with reason `invalid_event`, except on `canonical_` tables, where they halt the table and are retried in place indefinitely so no gap is written
- New events keep arriving with the same problem. With a DLQ, they keep landing in the DLQ; without one, `write_permanent` rejections are NAK'd and replayed forever and the topic's offsets stop advancing (a livelock)

**Resolution:**
1. Check the log lines above and `write_errors_total` / `messages_rejected_total` to identify the affected event name and table
2. Fix the underlying issue: apply missing migrations, update the flattener code, or fix the upstream data
3. If the data is genuinely invalid and should be skipped, set `skipFlattenErrors: true` for the table or deploy a code fix for the flattener
4. Restart consumoor after the fix is deployed

### Consumer Lag Growing

**Symptoms:**
- Kafka consumer lag increasing (`kafka_consumer_lag`, or Kafka tooling / Burrow / etc.)
- `messages_consumed_total` rate lower than production rate
- Everything else looks healthy (no errors, ClickHouse is fine)

**Causes:**
- ClickHouse write throughput is the bottleneck (check `write_duration_seconds`)
- Batch sizes too small causing excessive round-trips (check `batch_size` histogram; increase `outputBatchCount`)
- Single instance hitting connection pool limits (`chgo_pool_acquired_resources` at `chgo_pool_max_resources`, `chgo_pool_acquire_duration_seconds` rising)
- Per-table concurrency capped by the adaptive limiter (`adaptive_limiter_queued` high)
- Topics whose events fan out to many tables: a batch writes its tables one after another, so each batch takes longer and the topic needs more `maxInFlight`

**Tuning:**
- Increase `outputBatchCount` to write more rows per round-trip
- Increase `maxInFlight` (or a per-topic override) so more batches write concurrently
- Increase `maxConns` to allow more concurrent ClickHouse writes
- Increase ClickHouse resources (CPU, memory, disk I/O)
- Scale horizontally: run multiple consumoor instances with the same consumer group, or split topic patterns across instances

### DLQ Failures

**Symptoms:**
- `dlq_errors_total` rising
- `messages_rejected_total` flat for those reasons (it only counts rejections that reached the DLQ)
- Logs show `Batch write failed; replaying nacked messages` with `writing rejected message to dlq`

**Impact:**
- A message whose DLQ write fails is NAK'd. The stream replays the NAK'd messages of the batch with backoff (100ms doubling up to 5s) until they succeed or consumoor shuts down, holding the batch's in-flight slot and the partition's offsets meanwhile
- This can create a retry loop: message is permanently invalid, gets rejected, DLQ write fails, the message is replayed and rejected again
- A replayed message is written to all of its tables again, so tables that had already succeeded receive duplicates

**Resolution:**
1. Fix DLQ Kafka connectivity (check `rejectedTopic` Kafka broker reachability)
2. Do not remove `rejectedTopic` to get unstuck: without a DLQ, `decode_error` and `write_permanent` rejections are NAK'd (`no DLQ configured for rejected message`) and block offset advancement indefinitely; only `route_rejected` and `invalid_event` are counted and acknowledged
3. Monitor `messages_rejected_total` to understand the volume of rejected messages

### Missing Tables

**Symptoms:**
- Startup fails with `validating clickhouse tables` or `validating clickhouse columns` (default `failOnMissingTables: true`)
- With `failOnMissingTables: false`: startup logs `Registered route table does not exist in ClickHouse — INSERTs to this table will be permanently dropped`, then at runtime `write_errors_total` rises for the table and logs show `Failed to send ClickHouse batch` with ClickHouse's unknown table error and `Retrying failed tables with backoff`
- Despite the startup warning, the unknown table error is not classified as permanent: the batch is retried in place indefinitely (with `groupRetryMaxAttempts: 0`), stalling that topic's stream; nothing goes to the DLQ

**Cause:**
- ClickHouse migration not applied for a new table
- Wrong `tableSuffix` configuration (e.g. writing to `table_local` but only `table` exists)
- Wrong database in DSN

**Resolution:**
1. Apply the missing ClickHouse migrations
2. Verify DSN points to the correct database
3. Verify `tableSuffix` matches your ClickHouse table naming convention
4. Restart consumoor if it failed at startup. A running instance needs no restart -- the in-place retries succeed once the table exists

## Startup Failures

Common causes of startup failure:

| Cause | Symptom | Resolution |
|-------|---------|------------|
| **Invalid config** | Process exits immediately with validation error | Check logs for `invalid config:` prefix; fix YAML. Unknown keys are rejected too (`parsing config` error naming the field) |
| **Kafka unreachable** | `discovering kafka topics` error | Verify broker addresses; Kafka must be reachable at startup (no retry) |
| **No topics match** | `no kafka topics matched patterns` error | Only fatal with `topicRefreshInterval: 0`; otherwise the topic watcher waits for matching topics |
| **ClickHouse unreachable** | `opening clickhouse connection pool` error after 3 retries | Verify DSN; ClickHouse must be reachable (retries `maxRetries` times with backoff, then exits) |
| **Missing tables or columns** | `validating clickhouse tables` / `validating clickhouse columns` error | Apply migrations, or set `failOnMissingTables: false` to downgrade to warnings |
| **Unknown disabled events** | `unknown disabledEvents:` error | Check event names in `disabledEvents` match proto enum names exactly |
| **DSN parse error** | `parsing clickhouse DSN` error | Verify DSN format: `clickhouse://host:port/database` (native) or `http(s)://host:port/database` (HTTP) |
| **SASL password file missing** | `reading sasl password file` error | Verify path exists and is readable |

## Graceful Restart Procedure

1. **Send SIGTERM** (or SIGINT) to the consumoor process
2. **Streams drain in-flight batches.** Each topic stream waits up to half of `kafka.shutdownTimeout` (default 30s, so 15s). During this window:
   - The stream writes the partial batch it was collecting and stops reading new messages
   - In-flight batches finish their current INSERT (including its own retries); a table that still fails is not retried in place, so its messages stay uncommitted
   - If the window expires, the stream logs `Timed out waiting for in-flight batches during shutdown` and aborts the remaining batches (their INSERTs are cancelled with `KILL QUERY`)
3. **Offsets are committed.** Each stream commits its stored offsets synchronously and leaves its consumer group. Consumoor waits up to `kafka.shutdownTimeout` for every stream and the topic watcher to stop; past it, it logs `Timed out waiting for streams to stop; abandoning them` and moves on
4. **Writer stops.** Logs `Stopping consumoor` and `Stopping ClickHouse writer`, waiting for outstanding `KILL QUERY` cancellations
5. **Process exits**

**Monitor for:**
- Clean exit (exit code 0)
- Log line: `Consumoor stopped`
- If the process does not exit within ~35 seconds (`shutdownTimeout`, plus up to 5s for outstanding `KILL QUERY` cancellations), it may be stuck committing offsets or cancelling inserts -- check Kafka and ClickHouse connectivity

**Data loss considerations:**
- Messages consumed but not yet offset-committed will be replayed on restart (at-least-once)
- There are no buffered rows outside Kafka: a batch that fails or is aborted during shutdown is not committed and is replayed on restart, so the cost is duplicates rather than loss
- To minimize duplicates: ensure ClickHouse is healthy before initiating a restart

## Scaling Guidance

### Horizontal Scaling

- Run multiple consumoor instances with the **same consumer group** to partition Kafka topics across instances. Kafka rebalances partitions automatically.
- Run multiple instances with **different consumer groups** if you need independent processing of the same topics (e.g. writing to different ClickHouse clusters).
- Use **different topic patterns** (`kafka.topics` regex) to split event types across instances.

### Vertical Scaling

- Increase `maxConns` to allow more concurrent ClickHouse writes (default: 64)
- Increase `outputBatchCount` to write more rows per INSERT (default: 10000)
- Increase `maxInFlight` to write more batches per topic concurrently (default: 64), at the cost of higher memory usage
- Increase pod CPU/memory to handle more concurrent batches

## Configuration Tuning

### Key Knobs

The `clickhouse.writer` block was called `clickhouse.chgo`; that key is still accepted, but a config may set only one of them.

| Parameter | Path | Default | When to adjust |
|-----------|------|---------|----------------|
| `outputBatchCount` | `kafka.outputBatchCount` | 10000 | Increase for higher throughput (more rows per INSERT); decrease to reduce memory per batch. 0 = batch by `outputBatchPeriod` only |
| `outputBatchPeriod` | `kafka.outputBatchPeriod` | 5s | Decrease for lower latency; increase if batches are too small |
| `maxInFlight` | `kafka.maxInFlight` | 64 | Concurrent batches per topic stream; increase for more throughput, decrease if ClickHouse is overloaded or memory is tight |
| `commitInterval` | `kafka.commitInterval` | 5s | Decrease to reduce duplicate replay window on crash; increase to reduce Kafka commit overhead |
| `maxConns` | `clickhouse.writer.maxConns` | 64 | Increase when `chgo_pool_acquired_resources` sits at `chgo_pool_max_resources` |
| `queryTimeout` | `clickhouse.writer.queryTimeout` | 30s | Per INSERT attempt (0 disables); increase if large batches legitimately take longer to insert. Each INSERT also sends the attempt's remaining time as `max_execution_time`, so ClickHouse ends a timed-out insert itself without needing the KILL QUERY grant, and the client waits a tenth of `queryTimeout` longer (1 to 5 s) for that answer before it abandons the attempt; an explicit `insertSettings.max_execution_time` replaces it |
| `maxRetries` | `clickhouse.writer.maxRetries` | 3 | Increase if transient ClickHouse errors are frequent but recover quickly |
| `groupRetryMaxAttempts` | `clickhouse.writer.groupRetryMaxAttempts` | 0 | 0 retries transient write failures in place until they succeed, so backpressure pauses the Kafka input. N > 0 NAKs the messages after N retries; the stream then replays them with backoff (100ms up to 5s) until they succeed, rewriting them to every table they route to, so keep it at 0 unless you need that |
| `groupRetryMaxDelay` | `clickhouse.writer.groupRetryMaxDelay` | 30s | Cap on the in-place retry backoff (starts at `groupRetryBaseDelay`, default 1s); lower it to resume sooner after ClickHouse recovers |
| `sessionTimeoutMs` | `kafka.sessionTimeoutMs` | 30000 | Increase if rebalances are frequent due to missed heartbeats |
| `adaptiveLimiter.enabled` | `clickhouse.writer.adaptiveLimiter.enabled` | true | Per-table adaptive (Gradient2) concurrency limiting; INSERTs over the limit wait for a slot. Disable if all tables have uniform latency. `queueInitialRejectionFactor` and `queueMaxRejectionFactor` are validated but have no effect |
| `adaptiveLimiter.initialLimit` | `clickhouse.writer.adaptiveLimiter.initialLimit` | 8 | Starting concurrent INSERTs per table before adaptation |
| `adaptiveLimiter.maxLimit` | `clickhouse.writer.adaptiveLimiter.maxLimit` | 50 | Upper bound on concurrent INSERTs per table |
| `topicOverrides` | `kafka.topicOverrides.<topic>` | (none) | Per-topic overrides for `outputBatchCount`, `outputBatchPeriod`, and `maxInFlight`; matched by exact topic name |
| `tableSuffix` | `clickhouse.tableSuffix` | (empty) | Set to `_local` to bypass Distributed tables in clustered setups |

### Per-Table Overrides

Tables accept `skipFlattenErrors` and `insertSettings`, under `defaults` or per table (per-table `insertSettings` are merged over the defaults):

```yaml
clickhouse:
  defaults:
    skipFlattenErrors: false
  tables:
    beacon_api_eth_v1_beacon_committee:
      skipFlattenErrors: true
      insertSettings:
        insert_quorum: 2
        insert_quorum_timeout: 60000
```

### Canonical Tables

Tables with a `canonical_` prefix automatically get `insert_quorum: auto` (majority quorum) and `distributed_foreground_insert: 1` applied to their INSERT statements. Override these per-table if needed:

```yaml
clickhouse:
  tables:
    canonical_beacon_block:
      insertSettings:
        insert_quorum: 3
        insert_quorum_timeout: 60000
```
