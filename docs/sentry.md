# Sentry

Client that is run along side an [Ethereum consensus client](https://ethereum.org/en/developers/docs/nodes-and-clients/#consensus-clients) and collects data via the consensus client's [Beacon API](https://ethereum.github.io/beacon-APIs/). *You must run your own consensus client* and this sentry will connect to it via the consensus client's http server.

This sentry can output events to various sinks and it is **not** a hard requirement to run the [Xatu server](./server.md).

## Table of contents

- [Usage](#usage)
- [Requirements](#requirements)
- [Configuration](#configuration)
  - [OTLP log admission](#otlp-log-admission)
  - [WAP request and suppression timing](#wap-request-and-suppression-timing)
  - [`xatu` output](#output-xatu-configuration)
  - [`http` output](#output-http-configuration)
  - [Simple example](#simple-example)
  - [Xatu server output example](#xatu-server-output-example)
  - [HTTP server output example](#http-server-output-example)
  - [Complex example with multiple outputs example](#complex-example-with-multiple-outputs-example)
- [Running locally](#running-locally)

## Usage

Sentry requires a [config file](#configuration).

```bash
Usage:
  xatu sentry [flags]

Flags:
      --config string   config file (default is sentry.yaml) (default "sentry.yaml")
  -h, --help            help for sentry
```

## Requirements

- [Ethereum consensus client](https://ethereum.org/en/developers/docs/nodes-and-clients/#consensus-clients) with exposed [http server](https://ethereum.github.io/beacon-APIs/).
- *Optional* [server](./server.md) running with the [Coordinator](./server.md#coordinator) service enabled.

## Configuration

Sentry requires a single `yaml` config file. An example file can be found [here](../example_sentry.yaml). Values can be read from environment variables with `${VAR}`, see [Environment variables in config files](../README.md#environment-variables-in-config-files).

| Name| Type | Default | Description                                                                                                                                   |
| --- | --- | --- |-----------------------------------------------------------------------------------------------------------------------------------------------|
| logging | string | `info` | Log level (`panic`, `fatal`, `warn`, `info`, `debug`, `trace`)                                                                                |
| metricsAddr | string | `:9090` | The address the metrics server will listen on                                                                                                 |
| pprofAddr | string | | The address the [pprof](https://github.com/google/pprof) server will listen on. When ommited, the pprof server will not be started            |
| name | string |  | Unique name of the sentry                                                                                                                     |
| labels | object |  | A key value map of labels to append to every sentry event                                                                                     |
| ethereum.beaconNodeAddress | string |  | [Ethereum consensus client](https://ethereum.org/en/developers/docs/nodes-and-clients/#consensus-clients) http server endpoint                |
| ethereum.beaconSubscriptions | array<string> |  | List of [topcis](https://ethereum.github.io/beacon-APIs/#/Events/eventstream) to subscribe to. If empty, all subscriptions are subscribed to. 
| ntpServer | string | `time.google.com` | NTP server to calculate clock drift for events                                                                                                |
| proposerDuty.enabled | bool | `true` | Publish each epoch's proposer duties (one duties request and 32 events per epoch) |
| beaconCommittees.enabled | bool | `false` | Fetch and publish each epoch's beacon committees |
| attestationData.enabled | bool | `false` | Fetch attestation data from the beacon node on a schedule |
| attestationData.interval.every | string | `12s` | How often to fetch attestation data when `attestationData.interval.enabled` is set |
| forkChoice.enabled | bool | `false` | Fetch the beacon node's fork choice on a schedule |
| forkChoice.interval.every | string | `12s` | How often to fetch the fork choice when `forkChoice.interval.enabled` is set |
| execution.enabled | bool | `false` | Watch the execution client's mempool. A watcher whose execution client is unreachable retries in the background. `xatu_sentry_execution_watcher_up{watcher}` is 1 while it runs with its websocket or block subscription up; one that stays down for 2 minutes rebuilds the execution client and every watcher |
| execution.rpcAddress | string |  | Execution client JSON-RPC address, required when `execution.enabled` is set |
| execution.websocketEnabled | bool | `false` | Subscribe to new pending transactions over the WebSocket |
| execution.wsAddress | string |  | Execution client WebSocket address, required when `execution.websocketEnabled` is set |
| execution.txPoolContentEnabled | bool | `true` | Poll `txpool_content` for pending transactions. Set to `false` on Besu |
| execution.removedTxsEnabled | bool | `false` | Emit `MEMPOOL_TRANSACTION_REMOVED` (table `mempool_transaction_removed`) for each transaction that leaves the pool between two `txpool_content` polls without being included, classed as `replaced`, `nonce_consumed` or `dropped`. Needs `execution.txPoolContentEnabled`; each poll also reads the new blocks' transaction hashes and the senders' nonces |
| execution.fetchInterval | int | `45` | Seconds between `txpool_content` polls |
| execution.processingInterval | int | `3000` | Milliseconds between transaction processing batches |
| execution.rpcBatchSize | int | `15` | Transactions per batched RPC call |
| execution.maxConcurrency | int | `3` | Maximum concurrent batched RPC calls |
| execution.queueSize | int | `10000` | Size of the transaction processing queue |
| execution.processorWorkerCount | int | `40` | Transaction processing workers |
| execution.pruneDuration | int | `384` | Seconds to keep pending transactions before pruning |
| execution.stateSize.enabled | bool | `false` | Poll the execution client's state size (`debug_stateSize`) |
| execution.stateSize.triggerMode | string | `head` | When to poll the state size: `head`, `block` (needs `execution.websocketEnabled`) or `interval` |
| execution.stateSize.intervalSeconds | int | `12` | Seconds between state size polls in `interval` mode |
| otlp.enabled | bool | `false` | Receive client telemetry events as OTLP logs and send each one as its own Xatu event. See [OTLP log admission](#otlp-log-admission). |
| otlp.grpcAddr | string | `:4317` | Listen address of the OTLP LogsService and MetricsService over gRPC; empty disables it |
| otlp.httpAddr | string | `:4318` | Listen address of OTLP/HTTP protobuf logs at `/v1/logs` and metrics at `/v1/metrics`; empty disables it |
| otlp.metricNamePrefixes | array<string> | `[]` | Metric name prefixes to store. Each data point of a matching Sum, Gauge or Histogram metric becomes an `OTEL_METRICS_SUM`, `OTEL_METRICS_GAUGE` or `OTEL_METRICS_HISTOGRAM` event. Other metrics are accepted and discarded, and exponential histograms and summaries are rejected. |
| otlp.omitEventIds | bool | `false` | Send OTLP metric and telemetry events without an event ID, which makes them smaller and cheaper to send. Other events keep their IDs. Only enable it when every server these events reach produces Kafka messages without a key for events without an ID; older servers send all of them to one Kafka partition. |
| outputs | array<object> |  | List of outputs for the sentry to send data to                                                                                                |
| outputs[].name | string |  | Name of the output                                                                                                                            |
| outputs[].type | string |  | Type of output (`xatu`, `http`, `kafka`, stdout`)                                                                                             |
| outputs[].config | object |  | Output type configuration [`xatu`](#output-xatu-configuration)/[`http`](#output-http-configuration)/[`kafka`](#output-kafka-configuration)                                                                                      |

### OTLP log admission

Sentry converts logs using `EventName` and `eth.telemetry.schema_version`. A registered event `<family>.<name>` becomes `OTEL_<FAMILY>_<NAME>`. For example, `pq.*` events of `eth.telemetry/0.4`, `eth.telemetry/0.5` and `eth.telemetry/0.6` go to the `otel_pq_*` tables after downstream export and ingestion. See [the 0.4 rollout notes](telemetry-wire-04.md) for duty timing semantics and storage compatibility. Sentry needs beacon node metadata to decorate these events and can receive them while the beacon node is syncing.

For asynchronous `xatu` outputs, admission means a nonblocking handoff to the local output queue. All applicable outputs are required for confirmed admission. An output that deliberately filters a record is inapplicable. Full wire success also covers deliberately filtered and unsupported records. For synchronous `xatu` outputs and other output types, the admission result may be unknown. These outputs keep their existing delivery behavior, and an unknown result alone keeps its existing wire response.

- If a transient failure occurs before any record could have reached an output, Sentry returns `UNAVAILABLE` over gRPC or `503` over HTTP. Examples include unavailable beacon metadata and full queues that refused the entire request. Clients that support OTLP retries may resend the request.
- Otherwise, known per-record rejections produce OTLP `partial_success` with one rejection per input record, even if more than one required output refused it. An output may have received a record that another output refused. OTLP clients must avoid retrying a partial-success response. The response provides a count rather than individual record identities.
- Queue admission precedes asynchronous export and storage. The receiver can lose its response after a handoff. Collect output processor drops and export failures together with receiver metrics.

`xatu_sentry_otlp_log_records_total{event_name,result}` counts decoded input record attempts. `admitted` counts confirmed queue handoffs. Other results include `admission_rejected` for a known pre-handoff refusal, `admission_incomplete` if one required output refused while another may have acted, `admission_unknown` when admission cannot be established, `filtered` for intentional filtering at all outputs, `unsupported` for an unknown event/schema pair, `rejected` for conversion failures, `unavailable` for missing Sentry metadata, and `cancelled` for records skipped after the request was canceled. A request retry can repeat these counts.

### Wire 0.6 rollout and aggregate joins

Apply migration 046, then upgrade the downstream writers, event ingesters, and Sentries before enabling wire 0.6 emitters. Confirm a canary record reaches ClickHouse and monitor unsupported events, rejected records, and output drops. Keep earlier producer versions available during the upgrade. [Wire migration guide](https://github.com/ethDreamer/pq-measurement-spec/blob/2644078e0afb5e9f3d5de3f77cbd3767ea3882a4/guides/migrating-to-wire-0.6.md)

Wire 0.6 rows retain a source record digest. Identical retries collapse under `FINAL`. Conflicting rows remain visible when grouped by the source process and sequence, even when their source timestamps match. Review conflicts before joining. Earlier records keep their existing deduplication behavior.

Resolve each publication, complete receipt, incomplete receive, or processing record against `otel_pq_context` by `(process_id, context_id)`. For coverage, count unresolved contexts per deduplicated event and recompute when late contexts appear. Use `(network, genesis_root, genesis_date_time, message_topic, transport, identity_rule, native_id)` for publication-to-receiver identity. For wire 0.5, treat `message_gossip_id` as the GossipSub native ID and resolve the legacy context's `gossip_id_algorithm` to the matching rule. Wire 0.6 uses `message_gossip_message_id` and the context's GossipSub rule, or `(message_slot, message_aggregator_index, message_woof_header_root)` under the Waggle rule. Effective Waggle push and request timing belongs to the comparison context. [PQ aggregate identity](https://github.com/ethDreamer/pq-measurement-spec/blob/2644078e0afb5e9f3d5de3f77cbd3767ea3882a4/spec/pq.md#pq-encoding-and-identity)

Only complete receipts provide the `attempt_process_id` and `attempt_id` for processing joins. Read terminal tracking in `otel_pq_aggregate_receive_incomplete`. Both receive outcomes can have a Waggle readiness point and a sampled vector. Read the progress format to distinguish an omitted attachment from an observed tracker, and keep UInt32 max entries as unretained indices. Use `origin_dispatch_*` for the separately observed first peer dispatch. [PQ publication and receive semantics](https://github.com/ethDreamer/pq-measurement-spec/blob/2644078e0afb5e9f3d5de3f77cbd3767ea3882a4/spec/pq.md#aggregate-events)

### WAP request and suppression timing

Apply migration 050 and upgrade writers, event ingesters and Sentries before enabling `--telemetry-events=pq,wap`. Verify persisted canaries for each enabled hook. Registry 0.17.0 extends wire 0.6 with WAP coverage on PQ contexts, sampled request diagnostics on both receive outcomes, unsampled coverage visibility on Waggle processing attempts, and decisive suppression checks on committee duty revisions. Optional provider observations use `otel_pq_wap_service`. Include `OTEL_PQ_WAP_SERVICE` in applicable event allowlists when enabling that hook. [WAP contract](https://github.com/ethDreamer/pq-measurement-spec/blob/d3bbf2faba26687e9b56cf842416b4a1d21cb8f3/spec/wap.md)

For registry 0.18.0 apply migration 051 and upgrade the same components before enabling optional acceleration capture. On both receive outcomes, `wap_acceleration_strategy` records the assigned policy for an eligible duty. Keep baseline and never-activated cases when comparing time from eligibility. A NULL strategy leaves eligibility unknown. Join the duty by node, owning process, duty ID and revision when available. The two bitmaps describe local admissions and overlap. The per-piece vectors span the full tracker lifetime. Neither establishes which response supplied a piece. [Acceleration contract](https://github.com/ethDreamer/pq-measurement-spec/blob/14783f80904b0f84fbfc8122d05cd37b739755cc/spec/wap.md#covering-proof-acceleration)

Join WAP rows to `otel_pq_context` on `(process_id, context_id)`. Track unresolved contexts and resolve coverage after both records arrive. Request offsets are anchored at tracker creation, piece retention offsets at first valid retention, and provider response offsets at provider-side request decode. Zero is observed and `4294967295` is unreached by closure. Absent attachments leave nullable columns NULL and arrays empty. Vector-level missing markers have separate nullable columns. Only join the optional opaque request tags under the declared correlation scheme, with matching experiment, native aggregate ID and requested index. Compare suppression visibility to the duty check on comparable clocks. Visibility may precede pool insertion and survive a pool failure.

### Orbit proposer and verifier events

Apply migration 052 and upgrade event writers, ingesters and Sentries before enabling `--telemetry-events=orbit` or `--telemetry-events=cl,orbit`. Add the applicable `OTEL_ORBIT_CONTEXT`, `OTEL_ORBIT_DUTY_SCHEDULED`, `OTEL_ORBIT_DUTY_COMPLETED`, `OTEL_ORBIT_PROPOSAL_ATTEMPT` and `OTEL_ORBIT_BLOCK_VERIFICATION` names to event allowlists and verify persisted canaries on the enabled hooks. [Orbit contract](https://github.com/ethDreamer/pq-measurement-spec/blob/fbd01887e8869c4a4c8415082b25b15324648a5e/spec/orbit.md)

The five `otel_orbit_*` tables preserve the source clock process for each observed point, and leave a missing value NULL with its explicit reason in the corresponding `*_missing` column. Resolve the immutable context on `(process_id, context_id)` and use the owning process in duty revisions and attempt references. Scope queries to the network and keep production, experiment and replay modes separate. Query `FINAL` to collapse exact retries, and retain distinct source digests when records conflict.

### CL vote profiles and slot sampling

Apply migration 049 and upgrade the writers, event ingesters and Sentries before enabling `cl-ptc` or `cl-attestation`. Wire 0.6 carries both profiles through `otel_cl_context`, `otel_cl_object_publication` and `otel_cl_object_received`. Attestation membership snapshots and changes use `otel_cl_attestation_subscription`. Verify a persisted canary for each enabled profile. [Vote sampling contract](https://github.com/ethDreamer/pq-measurement-spec/blob/16faded61af4ca9f8073154cb8d1a0fc7c1a4bff/spec/cl.md#vote-slot-sampling)

Resolve observations against `otel_cl_context` by `(process_id, context_id)`. Compare the explicit epoch length and slot positions in `ptc_sampling_*` or `attestation_sampling_*` using `object_slot % slots_per_epoch`. The list includes every position when the producer uses the all-slot default. A late receipt still uses the slot of the signed vote. Subscription history runs across every slot and uses its own sequence per process, context and fork digest.

A NULL PTC epoch length and empty position array preserve an undeclared policy. Interpret this as all-slot coverage only when the instrumentation revision and deployment metadata establish registry 0.14.0 or 0.15.0 provenance. Otherwise leave coverage unknown. Legacy seeded attestation policies retain the epoch length, sample count and seed in `attestation_rotating_sampling_*`. Apply the pinned 0.15.0 schedule to those rows. Keep unresolved contexts and conflicting source records visible until reconciliation. [Sampling migration rules](https://github.com/ethDreamer/pq-measurement-spec/blob/16faded61af4ca9f8073154cb8d1a0fc7c1a4bff/guides/migrating-to-wire-0.6.md#registry-0160)

### P2P bandwidth metrics

Add the optional Waggle, stream, Req/Resp and selected protocol counters to the Sentry's metric allowlist as needed. These instruments use the `OTEL_METRICS_SUM` event and the `otel_metrics_sum` table.

```yaml
otlp:
  metricNamePrefixes:
    - eth.cl.gossip.
    - eth.cl.waggle.io
    - eth.cl.waggle.messages
    - eth.cl.p2p.stream.io
    - eth.cl.p2p.rpc.io
    - eth.cl.p2p.protocol.io
    - eth.cl.p2p.protocol.topic.io
    - eth.cl.p2p.protocol.remainder.io
```

Read `value_int` for exact byte and message totals, including values above 2⁵³. `value` retains the Float64 representation. A point flagged as having no recorded value has a NULL `value_int` and is missing for interval calculations. The receiver can admit points before it has received their traffic context. Resolve coverage by source process in `otel_cl_traffic_context`. Nullable hook fields and empty method arrays represent undeclared coverage. Explicit `not_exposed` and `not_applicable` statuses are retained.

Migration 045 adds stream and Req/Resp coverage. Migration 046 adds `waggle_io_*` columns for the optional Waggle aggregate coverage and hook placement. Apply both before enabling wire 0.6 producers. [Bandwidth profile](https://github.com/ethDreamer/pq-measurement-spec/blob/2644078e0afb5e9f3d5de3f77cbd3767ea3882a4/spec/bandwidth.md)

### Optional protocol and native object bandwidth

Registry 0.13.0 extends wire 0.6. Apply migration 047 and upgrade writers, event ingesters and Sentries before enabling the new context field, counters or object event. Update any metric or event output allowlist and verify a persisted canary. The earlier strict wire 0.6 Sentry rejects contexts carrying `protocol_io`. [Ingestion contract](https://github.com/ethDreamer/pq-measurement-spec/blob/51beb1f1eec2b21ee5f71b7ff9007c5fa9963c07/guides/ingestion.md#optional-bandwidth-profile)

The selected protocol counters use the same `otel_metrics_sum` route. Query `value_int` and retain the direction, family and category or remainder labels. Resolve source capability from `otel_cl_traffic_context`. Its `protocol_direction_*`, `protocol_category_*` and `protocol_object_*` arrays each align by position within their own group. A producer may declare only total I/O or only native object coverage. An omitted or unavailable path has unknown coverage.

`otel_cl_traffic_object_bytes` stores one source log per batch or seal. A batch has a `batch_index` and position-aligned `row_*` arrays in wire order. Use `arrayEnumerate(row_native_id)` minus one for the row position in `(process_id, event_seq, position)`. A seal has status and expected batch count. Its row arrays are empty. Nullable bytes and alias values preserve unavailable fields independently of explicit zero. The typed query protobuf includes companion NULL bitmaps for nullable array elements.

Read with `FINAL` and group by `(process_id, event_seq)` to inspect source variants before joining. Identical retries collapse while conflicting payloads, reused batch indices and different seals remain visible. Join contexts by `(process_id, context_id)` and keep unsealed, incomplete and unresolved windows available for later resolution. `event_date_time` is the measured source time at nanosecond precision, which can precede the end of a clock-uncertain window. Use `clock_uncertain_since_unix_ns` to identify overlapping coverage affected by a clock discontinuity. [Object window and cohort rules](https://github.com/ethDreamer/pq-measurement-spec/blob/51beb1f1eec2b21ee5f71b7ff9007c5fa9963c07/spec/bandwidth.md#batches-seals-and-cohort-coverage)

The current object-row contract covers aggregates, PTC votes, attestations, blocks, envelopes and full or partial data columns. Proposer preferences are accepted as a topic category and a coverage declaration, but the published object-row enum does not yet include them. Do not enable proposer-preference object rows until the producer and receiver share a contract that includes that kind.

### Output `xatu` configuration

Output configuration to send sentry events to a [Xatu server](./server.md).

| Name| Type | Default | Description |
| --- | --- | --- | --- |
| outputs[].config.address | string |  | The address of the server receiving events |
| outputs[].config.tls | bool |  | Server requires TLS |
| outputs[].config.headers | object |  | A key value map of headers to append to requests |
| outputs[].config.maxQueueSize | int | `51200` | The maximum queue size to buffer events for delayed processing. If the queue gets full it drops the events |
| outputs[].config.batchTimeout | string | `5s` | The maximum duration for constructing a batch. Processor forcefully sends available events when timeout is reached |
| outputs[].config.exportTimeout | string | `30s` | The maximum duration for exporting events. If the timeout is reached, the export will be cancelled |
| outputs[].config.maxExportBatchSize | int | `512` | MaxExportBatchSize is the maximum number of events to process in a single batch. If there are more than one batch worth of events then it processes multiple batches of events one batch after the other without any delay |

### Output `http` configuration

Output configuration to send sentry events to a http server.

| Name| Type | Default | Description |
| --- | --- | --- | --- |
| outputs[].config.address | string |  | The address of the server receiving events |
| outputs[].config.headers | object |  | A key value map of headers to append to requests |
| outputs[].config.maxQueueSize | int | `51200` | The maximum queue size to buffer events for delayed processing. If the queue gets full it drops the events |
| outputs[].config.batchTimeout | string | `5s` | The maximum duration for constructing a batch. Processor forcefully sends available events when timeout is reached |
| outputs[].config.exportTimeout | string | `30s` | The maximum duration for exporting events. If the timeout is reached, the export will be cancelled |
| outputs[].config.maxExportBatchSize | int | `512` | MaxExportBatchSize is the maximum number of events to process in a single batch. If there are more than one batch worth of events then it processes multiple batches of events one batch after the other without any delay |

### Output `kafka` configuration

Output configuration to send sentry events to a kafka server.

| Name                            | Type   | Default   | Allowed Values                      | Description                                                                                                                             |
| ------------------------------- | ------ |-----------|-------------------------------------|-----------------------------------------------------------------------------------------------------------------------------------------|
| outputs[].config.brokers        | string |           |                                     | Comma delimited list of brokers. Eg: `localhost:19091,localhost:19092`                                                                  |
| outputs[].config.topic          | string |           |                                     | Name of the topic. Mutually exclusive with `topicPattern`.                                                                              |
| outputs[].config.topicPattern   | string |           |                                     | Topic template with variables `${EVENT_NAME}` or `${event-name}`. Mutually exclusive with `topic`.                                      |
| outputs[].config.flushFrequency | string | `5ms`     |                                     | Deprecated: no longer delays sends. Batches are formed by `maxExportBatchSize` and `batchTimeout`; values above `5ms` are capped and logged. |
| outputs[].config.flushBytes     | int    | `1000000` |                                     | The maximum size (in bytes) of a single producer request batch per partition.                                                           |
| outputs[].config.maxRetries     | int    | `3`       |                                     | The maximum retries allowed for a single batch delivery. The batch would be dropped, if the producer fails to flush with-in this limit. |
| outputs[].config.compression    | string | `none`    | `none` `gzip` `snappy` `lz4` `zstd` | Compression to use.                                                                                                                     |
| outputs[].config.requiredAcks   | string | `leader`  | `none` `leader` `all`               | Number of ack's required for a succesful batch delivery.                                                                                |
| outputs[].config.partitioning   | string | `none`    | `none` `random`                     | Paritioning to use for the distribution of messages across the partitions.                                                              |
| outputs[].config.encoding       | string | `json`    | `json` `protobuf`                   | Serialization format for message values.                                                                                                |

### Simple example

```yaml
name: example-instance-001

ethereum:
  beaconNodeAddress: http://localhost:5052

outputs:
- name: standard-out
  type: stdout
```

### Xatu server output example

```yaml
name: example-instance-002

ethereum:
  beaconNodeAddress: http://localhost:5052

outputs:
- name: xatu-output
  type: xatu
  config:
    address: localhost:8080
```

### http server output example

```yaml
name: example-instance-003

ethereum:
  beaconNodeAddress: http://localhost:5052

outputs:
- name: http-basic-auth
  type: http
  config:
    address: http://localhost:8080
    headers:
      authorization: "Basic Someb64Value"
```

### kafka server output example

```yaml
name: example-instance-004

ethereum:
  beaconNodeAddress: http://localhost:5052

outputs:
- name: kafka-sink
  type: kafka
  config:
    brokers: localhost:19092
    topic: events
```

### Complex example with multiple outputs example

```yaml
logging: "debug"
metricsAddr: ":9090"
pprofAddr: ":6060"

name: example-instance

labels:
  ethpandaops: rocks

ntpServer: time.google.com

ethereum:
  beaconNodeAddress: http://localhost:5052

outputs:
- name: log
  type: stdout
- name: xatu-server
  type: xatu
  config:
    address: localhost:8080
    headers:
      authorization: Someb64Value
    maxQueueSize: 51200
    batchTimeout: 5s
    exportTimeout: 30s
    maxExportBatchSize: 512
- name: kafka-sink   
  type: kafka
  config:
    brokers: localhost:19092
    topic: events
```

## Running locally

```bash
# docker
docker run -d --name xatu-sentry -v $HOST_DIR_CHANGE_ME/config.yaml:/opt/xatu/config.yaml -p 9090:9090 -it ethpandaops/xatu:latest sentry --config /opt/xatu/config.yaml
# build
cargo build --release -p xatu
./target/release/xatu sentry --config sentry.yaml
# dev
cargo run -p xatu -- sentry --config sentry.yaml
```
