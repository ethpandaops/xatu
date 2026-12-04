# Sentry

Client that is run along side an [Ethereum consensus client](https://ethereum.org/en/developers/docs/nodes-and-clients/#consensus-clients) and collects data via the consensus client's [Beacon API](https://ethereum.github.io/beacon-APIs/). *You must run your own consensus client* and this sentry will connect to it via the consensus client's http server.

This sentry can output events to various sinks and it is **not** a hard requirement to run the [Xatu server](./server.md).

## Table of contents

- [Usage](#usage)
- [Requirements](#requirements)
- [Configuration](#configuration)
  - [OTLP log admission](#otlp-log-admission)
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
| outputs | array<object> |  | List of outputs for the sentry to send data to                                                                                                |
| outputs[].name | string |  | Name of the output                                                                                                                            |
| outputs[].type | string |  | Type of output (`xatu`, `http`, `kafka`, stdout`)                                                                                             |
| outputs[].config | object |  | Output type configuration [`xatu`](#output-xatu-configuration)/[`http`](#output-http-configuration)/[`kafka`](#output-kafka-configuration)                                                                                      |

### OTLP log admission

Sentry converts logs using `EventName` and `eth.telemetry.schema_version`. A registered event `<family>.<name>` becomes `OTEL_<FAMILY>_<NAME>`. For example, `pq.*` events of `eth.telemetry/0.4` and `eth.telemetry/0.5` go to the `otel_pq_*` tables after downstream export and ingestion. See [the 0.4 rollout notes](telemetry-wire-04.md) for duty timing semantics and storage compatibility. Sentry needs beacon node metadata to decorate these events and can receive them while the beacon node is syncing.

For asynchronous `xatu` outputs, admission means a nonblocking handoff to the local output queue. All applicable outputs are required for confirmed admission. An output that deliberately filters a record is inapplicable. Full wire success also covers deliberately filtered and unsupported records. For synchronous `xatu` outputs and other output types, the admission result may be unknown. These outputs keep their existing delivery behavior, and an unknown result alone keeps its existing wire response.

- If a transient failure occurs before any record could have reached an output, Sentry returns `UNAVAILABLE` over gRPC or `503` over HTTP. Examples include unavailable beacon metadata and full queues that refused the entire request. Clients that support OTLP retries may resend the request.
- Otherwise, known per-record rejections produce OTLP `partial_success` with one rejection per input record, even if more than one required output refused it. An output may have received a record that another output refused. OTLP clients must avoid retrying a partial-success response. The response provides a count rather than individual record identities.
- Queue admission precedes asynchronous export and storage. The receiver can lose its response after a handoff. Collect output processor drops and export failures together with receiver metrics.

`xatu_sentry_otlp_log_records_total{event_name,result}` counts decoded input record attempts. `admitted` counts confirmed queue handoffs. Other results include `admission_rejected` for a known pre-handoff refusal, `admission_incomplete` if one required output refused while another may have acted, `admission_unknown` when admission cannot be established, `filtered` for intentional filtering at all outputs, `unsupported` for an unknown event/schema pair, `rejected` for conversion failures, `unavailable` for missing Sentry metadata, and `cancelled` for records skipped after the request was canceled. A request retry can repeat these counts.

### P2P bandwidth metrics

To collect optional stream and Req/Resp byte counters, add the two names to the Sentry's existing allowlist. Both use the `OTEL_METRICS_SUM` event and the `otel_metrics_sum` table.

```yaml
otlp:
  metricNamePrefixes:
    - eth.cl.gossip.
    - eth.cl.p2p.stream.io
    - eth.cl.p2p.rpc.io
```

Read `value_int` for exact P2P byte totals, including values above 2⁵³. `value` retains the Float64 representation. A point flagged as having no recorded value has a NULL `value_int` and is missing for interval calculations. The receiver can admit points before it has received their traffic context. Resolve coverage by source process in `otel_cl_traffic_context`. Nullable hook fields and empty method arrays represent undeclared coverage. Explicit `not_exposed` and `not_applicable` statuses are retained.

Apply migration 045 and deploy updated storage writers and Sentries before enabling producers that emit the optional `stream_io` and `rpc_io` context fields. Allowlist these counters on the collecting Sentries. [Bandwidth profile](https://github.com/ethDreamer/pq-measurement-spec/blob/d1dad191fcf5c50bc1eddf3e9942eafc94163f1f/spec/bandwidth.md)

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
| outputs[].config.flushFrequency | string | `3s`      |                                     | The maximum time a single batch can wait before a flush. Producer flushes the batch when the limit is reached.                          |
| outputs[].config.flushBytes     | int    | `1000000` |                                     | The maximum size (in bytes) of a single batch before a flush. Producer flushes the batch when the limit is reached.                     |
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
