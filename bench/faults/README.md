# Fault scenarios

Each directory drives one component through failures (signals, kill and restart, sink and upstream outages) with the same script for the Go and the Rust binary, and prints one JSON result line per run. Events carry unique IDs, so `lost` and `duplicated` are exact counts. Run each scenario against both binaries several times; counts vary with timing (for example where a 1 s batch timer is when a signal arrives).

## Tools

`summary.py results.ndjson...` prints one Markdown table per component with every run's values for the mimicry, cl-mimicry and discovery scripts.

Build the binaries first: `/tmp/bin/xatu-go` from the Go baseline pinned in `bench/go.mod` (`(cd bench && CGO_ENABLED=1 go build -o /tmp/bin/xatu-go github.com/ethpandaops/xatu)`; `bench/README.md` says how to move the pin), and `/tmp/bin/xatu-rust` from `target/release/xatu`. The scripts build the mocks and tools they need into `/tmp/bin` and keep logs under `/tmp/faults/<component>/`.

### keysink

`keysink/` is an `http` output sink that records every event's `event.id` and a key chosen with `-key` (dotted JSON paths, the first non-empty one wins), so delivered, lost and duplicated events are exact counts. Its control address takes:

- `POST /mode?m=ok|delay|fail|hang|refuse` with `delay=2s` (`delay`) or `status=503` (`fail`): `refuse` closes the listener (connection refused), `hang` reads requests and never answers until the mode changes or the client gives up, `fail` answers `status` without recording anything.
- `GET /stats` (lines, unique and duplicate ids and keys, requests, rejected and aborted requests), `GET /keys` (key and count per line), `POST /reset`.

Events are recorded only when the sink answers 200 to a client that is still waiting. `keysink/harness.py` holds the process, metrics and keysink helpers the scripts share.

### idsink

`tools/idsink` is an http-output sink that identifies every event and can be switched into failure modes:

```sh
(cd bench && go build -o /tmp/bin/idsink ./faults/tools/idsink)
/tmp/bin/idsink -addr 127.0.0.1:25181 -control 127.0.0.1:25182 [-identity data|scrubbed]
```

- `-identity data` (default): an event is its name plus every top-level field except `event` and `meta`.
- `-identity scrubbed`: the whole event minus the fields that differ between two deliveries of the same message (event id and `date_time`, client id, `clock_drift`, and timing fields such as `slot_start_diff`). Use it when identifying fields live in `meta`, such as attestations.
- Control API: `GET /stats` (events, unique, duplicates, rejected, aborted, per event name), `GET /keys`, `POST /reset`, `POST /mode {"mode": "ok"|"error"|"hang"|"down", "status": 503, "delay_ms": 0}`. `down` closes the data listener so clients get connection refused, `hang` never answers, `error` answers with `status`, and `delay_ms` delays every answer. A request whose client gave up first is not counted.

## server

`server/faulttool` (Go, built on first use into `$FAULT_WORK`, default `/tmp/faults/server`) has five parts:

- `load`: CreateEvents over gRPC (or the HTTP ingester with `LOAD_VIA=http HTTP_INGESTER=true`) at a fixed offered rate. Every event gets a unique id (`<run>-<sequence>`), and every request is logged with its status, so acknowledged, failed and offered events are exact. Requests are retried like the `xatu` output does by default (3 attempts on Unavailable, Internal, ResourceExhausted, Unknown and Canceled, 0.5s exponential backoff, within a 30s deadline); `ATTEMPTS` and `REQUEST_TIMEOUT` change that.
- `sink`: an HTTP output destination that records every event id it accepts. `/mode?status=500`, `?delay=2s` and `?down=1` make it fail, slow or unreachable.
- `kafka-ids`: reads every message key (the event id) from a topic.
- `coord`: a coordinator client that upserts a cannon location with a strictly increasing epoch and creates fresh node records.
- `records`: one CreateNodeRecords batch of valid records with an enode URL whose public key is not on secp256k1 in the middle; it also reports go-ethereum's `enode.Parse` error for that record.

Each run writes to its own topic and directory, and `tally` compares the delivered ids with the request log. The result line reports, per sink: `delivered_unique`, `duplicated`, `lost_acked` (acknowledged to the caller but never delivered), `lost_offered` minus `lost_acked` (refused to the caller and not delivered), `delivered_unacked` (delivered although the caller saw a failure); plus the summed `xatu_processor_items_{dropped,failed,exported}_total`, the server's `grpc_server_handled_total` codes for CreateEvents, peak RSS, exit code and shutdown time.

| Script | Scenario |
| --- | --- |
| `sigterm.sh <impl> [sinks]` | SIGTERM after `TERM_AFTER` seconds while load continues. `FREEZE_CLIENT=1` freezes the load generator (SIGSTOP) during the shutdown, so its connections stay open without being read. |
| `sigkill.sh <impl> [sinks]` | SIGKILL, restart after `RESTART_AFTER` seconds, load continues. |
| `outage.sh <impl> <kafka\|http\|xatu> [sinks]` | Destination stopped (`OUTAGE_MODE=stop`) or frozen (`pause`) for `OUTAGE` seconds: the Kafka broker, the HTTP sink, or the downstream Go server behind the `xatu` output. `TERM_DURING_OUTAGE=1` sends SIGTERM halfway through the outage instead. |
| `slow.sh <impl> [sinks]` | HTTP sink slower than the offered load (`SINK_DELAY`), small output queue. |
| `partial.sh <impl> [sinks]` | HTTP sink answers `FAIL_STATUS` for `FAIL_SECONDS` while Kafka stays healthy. |
| `conn-age.sh <impl> [sinks]` | `keepAlive.maxConnectionAge` recycling connections with requests in flight. |
| `clickhouse.sh <impl> <sigterm\|sigkill\|outage\|pause>` | The `clickhouse` output (HEAD_V2 rows matched back to event ids through the block root) under restarts and a stopped or frozen ClickHouse node. Needs the compose ClickHouse cluster and its migrations. `CLICKHOUSE_DSN` overrides the output's DSN (default `clickhouse://default@127.0.0.1:9000/default`). |
| `coordinator.sh <impl> <sigterm\|sigkill\|pg-stop\|pg-pause>` | Coordinator persistence: cannon location and node records under server restarts and Postgres outages. |
| `invalid-records.sh <impl>` | One invalid record in a CreateNodeRecords batch: the gRPC result, `valid_stored` of `valid_offered` (and which positions), and the `xatu_server_coordinator_node_records_invalid_total` count. |

`sinks` is `kafka`, `http`, or both in write order (`kafka,http`). `SHIPPING=async` switches the outputs from the server's default sync shipping. `RATE`, `BATCH`, `WORKERS` and `LOAD_SECONDS` shape the load.

```sh
./server/sigterm.sh go kafka,http
./server/sigterm.sh rust kafka,http
LOAD_SECONDS=80 OUTAGE=45 REQUEST_TIMEOUT=60s ./server/outage.sh rust kafka
```

## clickhouse

`clickhouse/big-insert.sh <label> [native|http]` writes one cannon-sized batch (`ROWS`, default 1,050,000 identical `beacon_api_eth_v1_events_head` rows) through the Rust ClickHouse writer (`clickhouse/insert-driver`, built from this checkout into `$FAULT_WORK/target`, or `DRIVER=<binary>`) into a Distributed table over the compose cluster's two shards with `insert_distributed_sync: 1`, as a user (`nokill`) without the KILL grant. A materialized `sleepEachRow(SLEEP)` column keeps every insert slower than `TIMEOUT` (default `2s`) for `SLOW_FOR` seconds (default 8), so the first attempts time out and a later one succeeds. The result line has `committed` and `dup_rows` (rows are identical, so every extra commit shows as `committed - rows`), the driver's flush outcome, retries and `chgo_pool_*` gauges after the flush, and every initial and shard-2 insert from `system.query_log` as `[start s, end s, exception code, written rows]`, which shows whether an abandoned attempt kept running, committed, or overlapped its retry.

The consumoor scenarios run as the same `nokill` user with `CONSUMOOR_FAULTS_DSN=clickhouse://nokill@localhost:9000/faults` (or `http://nokill@localhost:8123/faults`) after `CREATE USER nokill IDENTIFIED WITH no_password` and `GRANT INSERT, SELECT ON faults.* TO nokill` on `xatu-clickhouse-01`.

## mimicry

`mimicry/fault.py <binary> <scenario>` runs mimicry against four `el-peer` mock peers announcing unique transactions at `--rate` per second for `--secs`, with the fault at `--at`. The mock reports which transactions it put on the wire (`GET /txs?set=wire`) and which bodies it sent (`set=served`); keysink keys events by transaction hash. `announced` is every transaction on the wire, `fetched` the ones whose body mimicry received, `lost` the announced ones that never reached the sink and `lost_after_fetch` the fetched ones that never reached it. Scenarios: `baseline`, `disconnect`, `disconnect-all`, `disconnect-request` (the peer drops the connection when mimicry next asks for transactions), `sink-refuse`, `sink-fail`, `sink-hang`, `sink-slow`, `sigterm`, `sigkill`, `coordinator-down` and `coordinator-hang` (xatu coordinator mode against the Go server and the compose Postgres, with every peer connection dropped during the outage). `--overlap 1` makes each transaction announced by one peer only, so a peer's queued hashes cannot be fetched from another peer. The fault fires at `--at` plus a random 0 to `--jitter` seconds, so it does not always hit the same phase of mimicry's 1 s fetch batches.

The el-peer mock's control API also takes `POST /disconnect?peer=<n|all>&on=now|request`.

## cl-mimicry

`cl-mimicry/fault.py <binary> <scenario>` streams the `production` Hermes corpus (`bench/scenarios/cl-mimicry`) at `--rate` trace events per second over TCP. `produced` is `xatu_cl_mimicry_decorated_event_total` (sampled until the process exits), `delivered` the unique event ids at the sink, `lost` the difference. Use `/tmp/bin/cl-mimicry-go` as the Go binary. Scenarios: `baseline`, `sink-refuse`, `sink-fail`, `sink-hang`, `sink-slow`, `sigterm` (slow sink, so the output queue holds events at the signal while input keeps streaming), `sigkill` and `input-disconnect`. `--variant` adds a suffix to the scenario name in the result, to tell runs with different settings apart.

## discovery

`discovery/fault.py <binary> <scenario>` crawls a 300-node `discv-net` network with the Go server as coordinator (compose Postgres, `docker compose up -d xatu-postgres xatu-postgres-migrator`). `stored_nodes` counts the mock's node ids that reached `node_record`, `lost_nodes` the rest. Scenarios: `baseline`, `coordinator-down`, `coordinator-hang` (from `--at`, default the start, for `--outage` seconds), `sigterm`, `sigkill`.

`discovery/invalid-neighbours.sh <binary> [server binary]` runs discovery with one protocol (`PROTO=v4`, the default, or `v5`) against a mock peer on `SENDER` (default `127.0.0.1`) that relays one node per relay case, with the Rust server (default `/tmp/bin/xatu-rust`) as coordinator, and lists the cases discovery `exported` to the coordinator and the ones it `dropped`. The cases are a public node, nodes on loopback, private, link-local, special-purpose (TEST-NET), multicast and unspecified addresses, a UDP port of 1024 or less, no TCP port and, for discv4, a public key that is not on secp256k1. The discv4 mock is `discovery/badpeer` (Go); the discv5 mock is `discovery/badpeer5` (Rust, sigp `discv5`, built into `$FAULT_WORK/target`), which serves the cases from its routing table. go-ethereum accepts a relayed loopback address only from a loopback sender and a LAN address only from a LAN sender, so the result depends on `SENDER`.

`discovery/relay-matrix.sh [go binary] [rust binary]` runs both binaries over discv4 and discv5 with the mock on `127.0.0.1`, `LAN_ADDR` (default: the first private IPv4 address on the host) and `WAN_ADDR` (default `11.0.0.1`, which must be assigned to the host first, for example `sudo ip addr add 11.0.0.1/32 dev lo`; avoid `100.64.0.0/10` on hosts running Tailscale, which drops it), and prints each combination's exported cases with `same` when Go and Rust match.

## sentry

`sentry/run.py <scenario> <go|rust> [options]` starts `beacon-sse-mock` (closed loop, `-unique-attestations`), `idsink` and the sentry, waits until it is ready, offers `--rate` SSE events per second, injects the fault, stops the sentry and prints the result. `sentry/matrix.sh` runs every scenario `REPEAT` times (default 3) for `IMPLS` (default `go rust`; `rust-orig` runs `/tmp/bin/xatu-rust-orig`), selected with `ONLY="name ..."`, appending to `sentry/results/matrix.jsonl`.

Needs `/tmp/bin/{xatu-go,xatu-rust,beacon-sse-mock,idsink,el-rpc-mock}`, and `sudo iptables`/`ss -K` for `vanish`.

| Scenario | Fault |
| --- | --- |
| `sigterm` | SIGTERM under load. |
| `sigkill` | SIGKILL under load, restart after `--restart-delay`, SIGTERM at the end. |
| `sink-outage` | Sink `down`, `error` (503) or `hang` for `--outage` seconds mid-run. |
| `sink-slow` | Sink answers after `--delay-ms`, so the queue fills; `--slow-shutdown` keeps it slow through SIGTERM. |
| `sse-kick` | The beacon node closes every SSE stream `--kicks` times; `--replay N` resends the last N events per topic on reconnect. |
| `beacon-restart` | The beacon node is SIGKILLed and restarted after `--outage` seconds. |
| `beacon-503` | Streams are closed and `/eth/v1/events` answers 503 for `--outage` seconds. |
| `vanish` | All beacon node traffic is dropped, its process and sockets vanish without FIN or RST, and a new one starts after `--outage` seconds. |
| `beacon-down-at-start` | The sentry starts while the beacon node is down. |
| `fetch-fail` | Paths in `--fail-paths` answer `--fail-status` for `--outage` seconds (`--slot-seconds 2` makes an epoch 64 s). |
| `el-fail` | The execution client answers 503 to every RPC for `--outage` seconds. |

`sentry/refused.sh [seconds]` runs the Go and Rust sentries side by side (default 2700 s) against mocks that refuse the `attestation`, `blob_sidecar` and `fast_confirmation` subscriptions with 400, as Nimbus and Grandine do, and serve Lighthouse's fork choice (`-lighthouse-fork-choice`: null parent root on the oldest node, nulls in `extra_data`, 400 for v2). It then closes every stream once and prints, per implementation, the refused subscription requests per topic, the `Failed to subscribe to event stream` lines, the reconnect time after the close, and how many fork choice snapshots are identical between the two.

`--max-pending N` makes the mock close a stream as Teku does with `--Xrest-api-max-pending-events` (default 250 there): an event that finds N events of that stream still unwritten starts a one-second tolerance, and the first event after it ends closes the stream; an event that finds fewer resets it. The closes are reported as `slow_closes` per topic, so `sigterm` with a high `--rate` and `--max-pending 250` shows whether a sentry reads its streams fast enough.

Result fields: `produced` (SSE events the mock flushed to the sentry's sockets, minus replays), `delivered`/`unique`/`duplicated` (SSE-derived events at the sink), `lost` (`produced - unique`), `loss_counted` (dropped plus failed counters cover the loss), `metrics_delta`, `gap_missed` (events the mock generated while a topic had no subscriber), `subscribes`/`subscribers_at_end`, `slow_closes`, `other_events` (duty, block and execution events), `exit_code` and `shutdown_s`.

## relay-monitor

Scripts in `relay-monitor/` run one scenario against one implementation and print one JSON line:
`./<scenario>.sh go|rust [relays] [args]`. `run_all.sh` runs every case `RUNS` times (default 3) for each
implementation in `IMPLS` and appends the lines to `results/<name>.jsonl`; `summarize.py results/*.jsonl` prints
the min–max table. `lib.sh` is shared setup: every run starts its own `mev-relay-mock` (relays 26181–26187,
beacon/control 26180), an `idsink` (26188, control 26189) or, where per-bid attribution is needed, `recsink.py`
(same ports), and a Go `xatu server` coordinator (26192) on the `xatu-postgres` container; the relay-monitor
serves metrics on 26190. Binaries: `BIN_GO` (default `/tmp/bin/xatu-go`), `BIN_RUST` (`/tmp/bin/xatu-rust-rm`),
`MOCK_BIN` (`/tmp/bin/mev-relay-mock-rm`, built from `bench/mocks/mev-relay`), `IDSINK_BIN`.

The mock runs with `load=100` (every scheduled fetch returns 100 new unique bids), `relay_unique=1` (the idle
bids served to forward-fill cursor requests differ per relay) and `track=1` (it records every bid it served in a
complete 200 response). `offered` is the number of unique (relay, slot, block hash) bids served; `delivered`
is the number of unique `MEV_RELAY_BID_TRACE_BUILDER_BLOCK_SUBMISSION` identities at the sink; `lost` =
offered − delivered; `duplicated` = bid events at the sink − unique; `acked` = `xatu_processor_items_exported_total`
(all event types); `loss_counted` is true when every lost bid was emitted and `items_dropped_total` +
`items_failed_total` cover it. Payload-delivered events are reported separately (`payload_*`) because Go emits
them twice by design (the slot-end fetch skips the duplicate cache), and `fetchProposerPayloadDelivered: false`
cannot switch them off in either implementation.

| Script | Scenario |
| --- | --- |
| `relay_errors.sh <impl> <relays> <mode> <pct>` | every relay fails `pct`% of requests for 20 s: `5xx`, `timeout` (hang 15 s, past the 10 s client timeout), `truncate` (half the JSON), `malformed` (one bid with `"slot":"not-a-slot"`), `reset` (connection closed mid-body), `stall` (half the body, then hang) |
| `relay_isolation.sh <impl> <relays> <mode> <bad>` | relays in the comma list `<bad>` fail 100% for 20 s while the rest stay healthy; `per_relay` shows whether healthy relays kept their rate |
| `sink_outage.sh <impl> <relays> down\|hang\|error <secs>` | idsink down/hung/503 mid-run, then back; reports peak RSS and queue depth |
| `slow_sink.sh <impl> <relays> <delay_ms>` | idsink answers after `delay_ms` with a 2000-item queue, 500-item batches and 1 worker, so the queue overflows |
| `sigterm.sh <impl> <relays> <sink_delay_ms> <relay_latency_ms>` | SIGTERM under load; per-bid attribution of loss to bids served before or after the signal |
| `sigterm_stuck_sink.sh <impl> <relays> hang\|down` | SIGTERM 5 s into a sink outage; shutdown time against the 30 s grace period |
| `sigterm_hung_relays.sh <impl> <relays> timeout\|stall` | SIGTERM while every relay hangs; shutdown must not wait for relay requests that have no data yet |
| `sigkill_restart.sh <impl> <relays> <sink_delay_ms>` | SIGKILL with a backlog (slow sink, 1 worker), restart after 5 s; compares lost forward-fill bids with the forward-fill location persisted in Postgres at kill time |
| `duplicates.sh <impl> <relays> repeat\|shared\|selfdup\|all` | the same bids returned by every fetch of a slot, by every relay, and twice within one response; expected duplicates per Go's `DuplicateBidCache` rules are one event per relay |

Mock controls added for these scenarios (`POST /mock/mode`, all default off): `truncate_pct`, `malformed_pct`,
`reset_pct`, `stall_pct`, `latency_ms`, `fault_relays=0,2` (limit faults to those relay indexes),
`relay_unique`, `repeat`, `shared`, `self_dup`, `track`; `GET /mock/served` lists every tracked bid
(relay index, slot, block hash, `load`/`slot`/`cursor`, first-served unix ms), `POST /mock/served/reset` clears
it, and `/mock/stats` adds `unique_bids_served` and `unique_bid_hashes_served`.

## consumoor

`consumoor/run.py <scenario> <binary> [--to <binary>]` drives consumoor (Kafka to ClickHouse) and counts every event exactly:

- `consumoor/tool` (`cd bench && go build -o /tmp/bin/consumoor-faults ./faults/consumoor/tool`) produces numbered `BEACON_API_ETH_V1_EVENTS_HEAD_V2` events (the id is the slot and the block root) into a 4-partition topic at a fixed rate, records each event's partition and offset, reads committed offsets and decodes the DLQ topic.
- Rows go to `faults.beacon_api_eth_v1_events_head`, a plain `MergeTree` copy of the head table, so ClickHouse neither replicates nor deduplicates and every inserted row is counted by id (`failOnMissingTables: false` lets consumoor start with only that table in the database).
- After a stop, `committed_snapshots` checks that every event below the committed offsets is in ClickHouse or the DLQ (`committed_not_durable` must be 0).
- The result has produced, delivered, `dlq_valid` (valid events that ended in the DLQ), `lost` (valid events in neither), `dup_rows`, the consumoor counters summed over every instance, each instance's exit code, shutdown time and peak RSS, and a timeline. `duplicates.tsv` and `lost.tsv` in the run directory list the ids.

Requirements: Kafka on `localhost:9092` (`docker compose -f docker-compose.yml -f bench/scenarios/consumoor/kafka.yaml up -d xatu-kafka`), ClickHouse from `bench/scenarios/consumoor/up.sh` (or the compose ClickHouse services plus the migrator), and the faults table:

```sh
docker exec -i xatu-clickhouse-01 clickhouse client -q "CREATE DATABASE IF NOT EXISTS faults"
docker exec -i xatu-clickhouse-01 clickhouse client -q "CREATE TABLE IF NOT EXISTS faults.beacon_api_eth_v1_events_head AS default.beacon_api_eth_v1_events_head_local ENGINE = MergeTree ORDER BY tuple()"
```

`consumoor/sweep.sh [scenario...]` runs every scenario `RUNS` times (default 3) against `GO_BIN` and `RS_BIN`, appending to `results.jsonl`; `consumoor/summarize.py results.jsonl` prints the comparison table. Scenarios share the ClickHouse table, so run them one at a time. Both implementations write over the native protocol; `CONSUMOOR_FAULTS_DSN=http://default@localhost:8123/faults` points them at the HTTP interface instead (Go accepts only native DSNs).

| Scenario | Fault |
| --- | --- |
| `sigterm`, `sigkill` | Stop the only instance 12 s into a 4,000 events/s stream, check committed offsets, restart it and drain. |
| `rebalance-term`, `rebalance-kill` | A second member joins the group at 8 s and is stopped (SIGTERM or SIGKILL) at 20 s while batches are in flight. |
| `rebalance-slow` | As `rebalance-term`, with inserts slowed to about 1 s each so revoked partitions always have batches in flight. |
| `rollout` | Rolling update: a second pod (`--to`, default the same binary) joins at 8 s and the first pod gets SIGTERM at 20 s. `--to` with the other implementation checks a mixed Go/Rust group. |
| `ch-down`, `ch-hang` | ClickHouse stopped (connection refused) or paused (connections hang) for 30 s. |
| `ch-slow` | Every insert sleeps about 3 s for 30 s (a `sleepEachRow` materialized column). |
| `ch-schema` | Column `epoch` renamed away for 20 s, so inserts fail with a schema error. |
| `ch-reject`, `ch-reject-nodlq` | ClickHouse rejects every block that contains an event with slot ≥ 4e9 (`CANNOT_PARSE_TEXT`, a permanent error); with a DLQ, and without one (the column is dropped after the run to unblock it). |
| `sigterm-ch-down`, `sigterm-ch-hang` | SIGTERM while ClickHouse is stopped or paused, with the default 30 s `queryTimeout` for the hang. |
| `kafka-restart` | `docker restart xatu-kafka` mid-run. |
| `poison-*` | Every n-th message is undecodable (`garbage`), a head event without a slot (`invalid`), or an event name without a route (`unrouted`); with and without a DLQ. |

## cannon

`cannon/` drives the consensus derivers (beacon API) and execution derivers (cryo), checkpointing through the server coordinator; see `cannon/README.md`.
