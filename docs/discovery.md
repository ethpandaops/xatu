# Discovery

Client that uses [Node Discovery Protocol v5](https://github.com/ethereum/devp2p/blob/master/discv5/discv5.md) and [Node Discovery Protocol v4](https://github.com/ethereum/devp2p/blob/master/discv4.md) to discover ethereum nodes around the network and send them to a [xatu server](./server.md). If [`xatu` P2P configuration](#p2p-xatu-configuration) is used, the client will periodically update the discovery boot nodes from the [xatu server](./server.md).

The client also requests a list of execution layer node records from the [xatu server](./server.md) and tries to connect. If the connection is successful it sends data back to the [xatu server](./server.md) with a summary of the [RLPx hello](https://github.com/ethereum/devp2p/blob/master/rlpx.md#hello-0x00) and [Etherum Wire Protocol status](https://github.com/ethereum/devp2p/blob/master/caps/eth.md#status-0x00) responses from the peer.

## Table of contents

- [Usage](#usage)
- [Requirements](#requirements)
- [Configuration](#configuration)
  - [Simple example](#simple-example)
- [Running locally](#running-locally)

## Usage

Discovery requires a [config file](#configuration).

```bash
Usage:
  xatu discovery [flags]

Flags:
      --config string   config file (default is discovery.yaml) (default "discovery.yaml")
  -h, --help            help for discovery
```

## Requirements

At least one [Server](./server.md) running with the [Coordinator](./server.md#coordinator) service enabled.

## Configuration

Discovery requires a single `yaml` config file. An example file can be found [here](../example_discovery.yaml). Values can be read from environment variables with `${VAR}`, see [Environment variables in config files](../README.md#environment-variables-in-config-files).

| Name| Type | Default | Description |
| --- | --- | --- | --- |
| logging | string | `warn` | Log level (`panic`, `fatal`, `warn`, `info`, `debug`, `trace`) |
| metricsAddr | string | `:9090` | The address the metrics server will listen on |
| pprofAddr | string | | The address the [pprof](https://github.com/google/pprof) server will listen on. When ommited, the pprof server will not be started |
| coordinator | object |  | [Coordinator](./server.md#coordinator) configuration |
| coordinator.type | string | `xatu` | Where node records are kept: `xatu` (a [xatu server](./server.md) coordinator) or `clickhouse` (a `discovery_node_record` table, created if missing) |
| coordinator.address | string |  | `xatu` type only. The address of the [xatu server](./server.md) |
| coordinator.clickhouse.dsn | string |  | `clickhouse` type only. DSN of the database holding `discovery_node_record`, such as `clickhouse://default:password@localhost:9000/mainnet` |
| coordinator.clickhouse.tls | object |  | `clickhouse` type only. TLS for that database (`enabled`, `caFile`, `certFile`, `keyFile`, `insecureSkipVerify`); `xatu run` sets it from `clickhouse.tls` when it sets the DSN |
| coordinator.maxQueueSize | int | `51200` | The maximum queue size to buffer node records for delayed processing. If the queue gets full it drops the node records |
| coordinator.batchTimeout | string | `5s` | The maximum duration for constructing a batch. Processor forcefully sends available node records when timeout is reached |
| coordinator.exportTimeout | string | `30s` | The maximum duration for exporting node records. If the timeout is reached, the export will be cancelled |
| coordinator.maxExportBatchSize | int | `512` | MaxExportBatchSize is the maximum number of node records to process in a single batch. If there are more than one batch worth of node records then it processes multiple batches of node records one batch after the other without any delay |
| coordinator.concurrentExecutionPeers | string | `100` | Max number of simultaneous executions that will be dialed |
| p2p.type | string |  | Type of output (`xatu`, `static`) |
| p2p.config | object |  | P2P type configuration [`xatu`](#p2p-xatu-configuration)/[`static`](#p2p-static-configuration) |

### P2P `xatu` configuration

P2P configuration to get node records to discover from the [Xatu server coordinator](./server.md#coordinator).

| Name| Type | Default | Description |
| --- | --- | --- | --- |
| p2p.config.address | string |  | The address of the server receiving events |
| p2p.config.tls | bool |  | Server requires TLS |
| p2p.config.headers | object |  | A key value map of headers to append to requests |
| p2p.config.discV4 | bool | `true` | enable Node Discovery Protocol v4 *Note: both Node Discovery Protocol v4 and v5 can be enabled at the same time* |
| p2p.config.discV5 | bool | `true` | enable Node Discovery Protocol v5 *Note: both Node Discovery Protocol v4 and v5 can be enabled at the same time* |
| p2p.config.restart | string | `2m` | Time between initiating discovery scans and fetching new node record, will generate a fresh private key each time |
| p2p.config.networkIds | array<string> |  | List of network ids to filter node records by (decimal format, eg. '1' for mainnet) |
| p2p.config.forkIdHashes | array<string> |  | List of [Fork ID hash](https://eips.ethereum.org/EIPS/eip-2124) to filter node records by (hex string) |

### P2P `static` configuration

P2P configuration to statically set discovery node records (boot nodes).

| Name| Type | Default | Description |
| --- | --- | --- | --- |
| p2p.config.discV4 | bool | `true` | enable Node Discovery Protocol v4 *Note: both Node Discovery Protocol v4 and v5 can be enabled at the same time* |
| p2p.config.discV5 | bool | `true` | enable Node Discovery Protocol v5 *Note: both Node Discovery Protocol v4 and v5 can be enabled at the same time* |
| p2p.config.restart | string | `2m` | Time between initiating discovery scans, will generate a fresh private key each time |
| p2p.config.bootNodes | array<string> |  | List of boot nodes to connect to |
| p2p.config.networkIds | array<string> |  | List of network ids to keep execution statuses for (decimal format). When set, execution statuses are also sent to the outputs |
| p2p.config.forkIdHashes | array<string> |  | List of [Fork ID hash](https://eips.ethereum.org/EIPS/eip-2124) to keep execution statuses for (hex string) |

### Simple Static Example

```yaml
logging: info
metricsAddr: :9090
pprofAddr: :6060

coordinator:
  address: localhost:8080
  concurrentExecutionPeers: 100

p2p:
  type: static
  config:
    discV4: true
    discV5: true
    restart: 2m
    bootNodes:
      - enr:-Jq4QItoFUuug_n_qbYbU0OY04-np2wT8rUCauOOXNi0H3BWbDj-zbfZb7otA7jZ6flbBpx1LNZK2TDebZ9dEKx84LYBhGV0aDKQtTA_KgEAAAD__________4JpZIJ2NIJpcISsaa0ZiXNlY3AyNTZrMaEDHAD2JKYevx89W0CcFJFiskdcEzkH_Wdv9iW42qLK79ODdWRwgiMo
```

### Simple Xatu Example

```yaml
logging: info
metricsAddr: :9090
pprofAddr: :6060

coordinator:
  address: localhost:8080
  concurrentExecutionPeers: 100

p2p:
  type: xatu
  config:
    address: localhost:8080
    discV4: true
    discV5: true
    restart: 2m
    networkIds: [1]
    forkIdHashes: [0xf0afd0e3]
```

## Running locally

```bash
# docker
docker run -d --name xatu-discovery -v $HOST_DIR_CHANGE_ME/config.yaml:/opt/xatu/config.yaml -p 9090:9090 -it ethpandaops/xatu:latest discovery --config /opt/xatu/config.yaml
# build
cargo build --release -p xatu
./target/release/xatu discovery --config discovery.yaml
# dev
cargo run -p xatu -- discovery --config discovery.yaml
```