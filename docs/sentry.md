# Sentry

Client that is run along side an [Ethereum consensus client](https://ethereum.org/en/developers/docs/nodes-and-clients/#consensus-clients) and collects data via the consensus client's [Beacon API](https://ethereum.github.io/beacon-APIs/). *You must run your own consensus client* and this sentry will connect to it via the consensus client's http server.

This sentry can output events to various sinks and it is **not** a hard requirement to run the [Xatu server](./server.md).

## Table of contents

- [Usage](#usage)
- [Requirements](#requirements)
- [Configuration](#configuration)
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
| execution.head.enabled | bool | `false` | Collect execution blocks at chain head by hash and send their header, transactions, receipts and logs as `EXECUTION_HEAD_BLOCK`, `EXECUTION_HEAD_TRANSACTION`, `EXECUTION_HEAD_RECEIPTS` and `EXECUTION_HEAD_LOGS`. Each beacon block the sentry fetches triggers its payload's block hash, or from Gloas its bid's parent block hash; subscribe to `execution_payload` too to also collect Gloas payloads that nothing builds on. Needs `execution.enabled`. Send these events through their own `xatu` output with `shippingMethod: sync` on the output itself, beside `type` (under `config` it is ignored), and `maxQueueSize: 256` and `maxExportBatchSize: 16` under its `config`, and exclude them from the other outputs with `excludeEventNames`, so a server that rejects them cannot take other events with it. Sync shipping holds the collector back while the output catches up, so the up to 1,024 events from one walk after a restart are not dropped from a full queue. Restart the collectors of a network one at a time. A walk sends its blocks oldest first, but the Kafka output spreads events across partitions, so after a restart its rows can land a few seconds out of order. While another collector keeps writing every block on time, those late copies only duplicate rows already there. If every collector restarts at once, xatu-cbt's `_head` models can pass a height before its rows land and never go back to it. A block one of the outputs did not accept is not counted as sent: it goes again after 12 s, doubling up to 5 minutes, for 12 attempts over about 40 minutes, while newer blocks go ahead of it. A block is sent whole each time, so an output that refuses one kind of event still gets the others. Each refused attempt counts in `execution_head_failures_total{reason="undelivered"}`, a retry for which the sentry could not get the block from its execution node in `reason="redelivery_fetch"` (and in `reason="block"` too when the node did not serve its header), a block given up on in `reason="redelivery_exhausted"`, and one pushed out of the 1,024-block retry list in `reason="redelivery_dropped"`. `reason="block"` counts blocks the node does not serve. A new head whose header the node does not serve in 10 tries is not tried again; the next head's walk reaches it. An older block whose header it does not serve in 10 tries ends the walk there, and the newer blocks go out ahead of it. That block, and one the node does not serve in full when first seen, join the retry list too. Each retry walks back from the block first, so the unsent blocks behind it go out ahead of it. A block given up on counts as sent, so it is not tried again until a restart, even once the outputs recover. The retry list lives in memory, so a restart only sends again what its walk back to finality reaches. While an output hangs, each event of a block waits out its export timeout, so new blocks queue behind it. Rows sent again arrive late, so if every collector of a network failed the same block, xatu-cbt's `_head` models may already have passed it. Only a `sync` output reports a failed export back, so this needs `shippingMethod: sync`; the sentry warns at startup about an async output that takes head events, except `s3blobstore`, which uploads inline |
| outputs | array<object> |  | List of outputs for the sentry to send data to                                                                                                |
| outputs[].name | string |  | Name of the output                                                                                                                            |
| outputs[].type | string |  | Type of output (`xatu`, `http`, `kafka`, stdout`)                                                                                             |
| outputs[].config | object |  | Output type configuration [`xatu`](#output-xatu-configuration)/[`http`](#output-http-configuration)/[`kafka`](#output-kafka-configuration)                                                                                      |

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
