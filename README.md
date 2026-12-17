# <img src="./assets/xatu.png" height="40" alt="Xatu Logo"> Xatu

Ethereum network monitoring with collection clients and a centralized server for data pipelining.


> [!IMPORTANT]  
> EthPandaOps publishes all the data we collect with Xatu. Check it out [here](https://github.com/ethpandaops/xatu-data)

## Overview

Xatu can run in multiple modes. Each mode can be run independently. The following diagram shows the different modes and how they interact with each other and other services.

```

             ┌───────────┐                      ┌───────────┐
             │ CONSENSUS │                      │ EXECUTION │
             │P2P NETWORK│                      │P2P NETWORK│
             └─────▲─────┘                      └─────▲─────┘
                   │                            ┌─────┘───────┐
      ┌────────────┘                            │             │
      │                                         │             │
┌─────▲─────┐                                   │             │
│ CONSENSUS │                                   │             │
│   CLIENT  ◄─────┐                             │             │
└─────▲─────┘     │                             │             │
      │           │                             │             │
  ┌───▼────┐ ┌────▼─────┐                 ┌─────▼─────┐ ┌─────▼─────┐
  │  XATU  │ │   XATU   │                 │   XATU    │ │   XATU    │
  │ SENTRY │ │  CANNON  │                 │  MIMICRY  │ │ DISCOVERY │
  └───┬────┘ └─────┬────┘                 └─────┬─────┘ └─────┬─────┘
      │            │                            │             │
      │            │                            │             │
      │       ┌────▼─────┐                      │             │
      └───────►          ◄──────────────────────┘─────────────┘
              │   XATU   │
              │  SERVER  │    ┌─────────────┐
              │          ◄────► PERSISTENCE │
              │          │    └─────────────┘
              └─────┬────┘
                    │
                    │
                    ▼
              DATA PIPELINE
```

### Modes

Follow the links for more information on each mode.

- [**Server**](./docs/server.md) - Centralized server collecting events from various clients and can output them to various sinks.
- [**Sentry**](./docs/sentry.md) - Client that runs along side a [Ethereum consensus client](https://ethereum.org/en/developers/docs/nodes-and-clients/#consensus-clients) and collects data via the consensus client's [Beacon API](https://ethereum.github.io/beacon-APIs/). _You must run your own consensus client_ and this projects sentry will connect to it via the consensus client's http server.
- [**Discovery**](./docs/discovery.md) - Client that uses the [Node Discovery Protocol v5](https://github.com/ethereum/devp2p/blob/master/discv5/discv5.md) and [Node Discovery Protocol v4](https://github.com/ethereum/devp2p/blob/master/discv4.md) to discovery nodes on the network. Also attempts to connect to execution layer nodes and collect meta data from them.
- [**Mimicry**](./docs/mimicry.md) - Client that collects data from the execution layer P2P network.
- [**Cannon**](./docs/cannon.md) - Client that runs along side a [Ethereum consensus client](https://ethereum.org/en/developers/docs/nodes-and-clients/#consensus-clients) and collects canonical finalized data via the consensus client's [Beacon API](https://ethereum.github.io/beacon-APIs/). _You must run your own consensus client_ and this projects cannon client will connect to it via the consensus client's http server.
- [**Sentry Logs**](./docs/sentry-logs.md) - Vector-based log collection for Ethereum execution client structured logs. Collects block execution metrics and sends them to Xatu server via HTTP.
- [**Forky backfill**](./docs/forky-backfill.md) - Writes the fork choice dumps [Forky](https://github.com/ethpandaops/forky) has stored in S3 to the outputs as fork choice events, so ClickHouse gets the same per-dump summary rows for history as sentries write live.
- [**Run**](./docs/run.md) - Runs several of the modes above (server, sentry, discovery, mimicry, cannon, relay monitor) in one process, writing straight to one ClickHouse database whose schema it applies on start. Suited to small deployments such as a local devnet.

## Getting Started

### Download a release

Download the latest `xatu_<version>_linux_<arch>.tar.gz` from the [Releases page](https://github.com/ethpandaops/xatu/releases). The archive holds the binary as `xatu-<version>`. Extract and run with:

```
tar -xzf xatu_<version>_linux_amd64.tar.gz
./xatu-<version> <server|sentry|discovery|mimicry> --config your-config.yaml
```

### Build from source

The `xatu` binary is a Rust workspace at the repository root ([`crates/`](./crates)). Building it needs the toolchain pinned in `rust-toolchain.toml`, `protoc` and `cmake`:

```bash
cargo build --release -p xatu
./target/release/xatu sentry --config example_sentry.yaml
```

Each mode is a cargo feature, so `cargo build --release -p xatu --no-default-features --features sentry` builds a binary with only the sentry.

### Go packages

The repository root is the Go module `github.com/ethpandaops/xatu/v2`, a client library for other projects: [`pkg/proto`](./pkg/proto) holds the protobuf definitions and their generated Go bindings (including the typed ClickHouse read package [`pkg/proto/clickhouse`](./pkg/proto/clickhouse)), and [`pkg/output`](./pkg/output) the `xatu`, `http` and `stdout` sinks that ship events to a xatu server, with [`pkg/processor`](./pkg/processor) and [`pkg/observability`](./pkg/observability). The Go implementations of the `xatu` binary, the consensus layer mimicry event processor and the `kafka`, `clickhouse` and `s3blobstore` sinks have been removed; earlier releases of the `github.com/ethpandaops/xatu` module still contain them.

### Environment variables in config files

The `server`, `sentry`, `cannon`, `consumoor`, `mimicry`, `discovery` and `relay-monitor` config files can read values from environment variables, so credentials don't need to be written into the file:

```yaml
persistence:
  connectionString: "postgres://xatu:${XATU_DB_PASSWORD}@postgres:5432/xatu"
addr: "${XATU_ADDR:-:8080}"
```

- `${VAR}` is replaced with the value of `VAR`. If `VAR` is unset or empty, xatu exits at startup with an error naming it.
- `${VAR:-default}` is replaced with the value of `VAR`, or with `default` when `VAR` is unset or empty.
- A bare `$VAR`, `$$` and an unclosed `${` are left as written.
- Only values are expanded, after the YAML is parsed, so a variable's value is used exactly as set, whatever characters it contains. Keys and comments are not expanded.
- An unquoted placeholder takes the type of its value, so `port: ${PORT}` can set a number, and an unquoted value that expands to nothing, such as `timeout: ${TIMEOUT:-}`, is unset and takes the field's default. A quoted placeholder, or a value such as `null`, is always a string.
- `${EVENT_NAME}` and `${event-name}` are not expanded, because the kafka output's `topicPattern` uses them.

### Install via bash script

View the install script [here](./install.sh). You can run the following to install:
```
curl -sL https://raw.githubusercontent.com/ethpandaops/xatu/master/install.sh | bash
```

To change the install location of the binary you can run and change the `BASE_INSTALL_PATH` variable:
```
curl -sL https://raw.githubusercontent.com/ethpandaops/xatu/master/install.sh | BASE_INSTALL_PATH=~/.local/bin bash
```

To uninstall the binary you can run:
```
curl -sL https://raw.githubusercontent.com/ethpandaops/xatu/master/install.sh | bash -s uninstall
```

### Docker

Available as a docker image at [ethpandaops/xatu](https://hub.docker.com/r/ethpandaops/xatu/tags)

#### Images

- `latest` - distroless, multiarch
- `debian-latest` - debian, multiarch
- `$version` - distroless, multiarch, pinned to a release (i.e. `0.4.0`)
- `$version-debian` - debian, multiarch, pinned to a release (i.e. `0.4.0-debian`)

### Kubernetes via Helm

[Read more](https://github.com/ethpandaops/ethereum-helm-charts/tree/master/charts/xatu)

```
helm repo add ethereum-helm-charts https://ethpandaops.github.io/ethereum-helm-charts

helm install xatu ethereum-helm-charts/xatu -f your_values.yaml
```

### Locally via docker compose

```bash
docker compose up --detach
```

This will setup a pipeline to import events from Xatu server into a clickhouse instance. This will **not** run `sentry`/`discovery`/`mimicry`/`cannon` clients but allow you run them locally and connect to the server.

There is also a grafana instance running with dashboards that can be used to visualize the data.

Exposed ports:

- `8080` - Xatu server
- `9000` - Clickhouse native port
- `8123` - Clickhouse http port
- `3000` - Grafana

Links:

- [Clickhouse playground](http://localhost:8123/play)
- [Grafana](http://localhost:3000)

Example sentry config to connect to the server:

```yaml
logging: "info"
metricsAddr: ":9095"

name: example-instance

labels:
  ethpandaops: rocks

ntpServer: time.google.com

ethereum:
  # connect to your own consensus client
  beaconNodeAddress: http://localhost:5052

forkChoice:
  enabled: false

attestationData:
  enabled: false

beaconCommittees:
  enabled: false

# on by default; one duties request and 32 events per epoch
proposerDuty:
  enabled: true

outputs:
  - name: xatu
    type: xatu
    config:
      address: localhost:8080
      tls: false
      maxQueueSize: 51200
      batchTimeout: 5s
      exportTimeout: 30s
      maxExportBatchSize: 5
      connections: 3
```

### Local clickhouse

You can start up the clickhouse cluster only with migrations automatically applied. You might want to do this to play with out [Xatu data](https://github.com/ethpandaops/xatu-data) locally.

```bash
docker compose --profile clickhouse up --detach
```

### Building xatu changes

When making changes to the xatu codebase, you can build the docker image with the following command:

```bash
docker compose up -d --build
```

### Cleaning up docker volumes

We use docker volumes to store data between restarts. If you would like to clean up the volumes, you can do so with the following command:

```bash
docker compose down -v
```

## Contributing

Contributions are greatly appreciated! Pull requests will be reviewed and merged promptly if you're interested in improving Xatu!

1. Fork the project
2. Create your feature branch:
   - `git checkout -b feat/new-output`
3. Commit your changes:
   - `git commit -m 'feat(sentry): new output`
4. Push to the branch: -`git push origin feat/new-output`
5. Open a pull request

## Contact

Sam - [@samcmau](https://twitter.com/samcmau)

Andrew - [@savid](https://twitter.com/Savid)
