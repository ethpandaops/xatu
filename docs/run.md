# Run

Runs several Xatu services in one process from one config file, all writing to one ClickHouse database. It is meant for small, self-contained deployments such as a local devnet: one ClickHouse and one `xatu run` replace the server, Kafka, consumoor, Postgres and their migrators.

On start it:

1. Applies the embedded `xatu` schema to the database named in `clickhouse.dsn`, creating the database if it is missing (the same as [`xatu migrate clickhouse`](#migrations)).
2. Starts every service in `services`, each writing straight to that database.
3. Serves the metrics of all services on `metricsAddr`.

## Usage

```bash
Usage:
  xatu run [flags]

Flags:
      --config string   config file (default is xatu.yaml) (default "xatu.yaml")
  -h, --help            help for run
```

## Configuration

An example file can be found [here](../example_run.yaml). Values can be read from environment variables with `${VAR}`, see [Environment variables in config files](../README.md#environment-variables-in-config-files).

| Name | Type | Default | Description |
| --- | --- | --- | --- |
| logging | string | `info` | Log level (`panic`, `fatal`, `warn`, `info`, `debug`, `trace`) |
| metricsAddr | string | `:9090` | The address the metrics of every service are served on |
| clickhouse.dsn | string |  | The ClickHouse database every service writes to, such as `clickhouse://default:password@localhost:9000/mainnet`. ClickHouse needs a `{cluster}` macro and a Keeper, as the schema uses replicated tables |
| clickhouse.tls | object |  | TLS for the DSN (`enabled`, `caFile`, `certFile`, `keyFile`, `insecureSkipVerify`), used by the migration, every service's ClickHouse output and the cannon and discovery coordinators |
| clickhouse.migrate | bool | `true` | Apply the embedded schema to the database before starting |
| clickhouse.insertSettings | object |  | ClickHouse settings added to every service's INSERTs. `canonical_*` tables default to `insert_quorum: auto`, which a single replica never satisfies, so set `insert_quorum: 0` on a single-node ClickHouse |
| services | array<object> |  | The services to run. At most one of each type |
| services[].name | string |  | Name of the service, used in its logs and as the name of a cannon, sentry, mimicry or relay monitor that sets none |
| services[].type | string |  | `server`, `cannon`, `sentry`, `mimicry`, `relay-monitor` or `discovery` |
| services[].config | object |  | The same config as `xatu <type>` takes, see [server](./server.md#configuration), [cannon](./cannon.md#configuration), [sentry](./sentry.md#configuration), [mimicry](./mimicry.md#configuration), [relay monitor](../example_relay_monitor.yaml) and [discovery](./discovery.md#configuration) |

Each service gets these defaults, which its `config` can override:

- `server`: the event ingester is enabled, with a ClickHouse output to `clickhouse.dsn` ahead of any outputs in `config`. The coordinator, persistence and GeoIP stay off unless configured.
- `cannon`: a ClickHouse output to `clickhouse.dsn` ahead of any outputs in `config`, and `coordinator.type: clickhouse`, which keeps deriver positions in a `cannon_location` table in the same database.
- `sentry`, `mimicry` and `relay-monitor`: a ClickHouse output to `clickhouse.dsn` ahead of any outputs in `config`, shipping asynchronously so events are written in batches.
- `discovery`: the same output, and `coordinator.type: clickhouse`, which keeps node records in a `discovery_node_record` table in the same database instead of a xatu server's Postgres.

A service's own `metricsAddr` is ignored; `metricsAddr` above serves them all.

Every log line a service writes carries its name as `service`. The exception is lines from tasks that a library spawns internally, such as alloy's WebSocket backend or tokio-postgres's connection task: these have no `service` field.

## Failures and restarts

A service is ready once its config is valid and it is listening and connected: the server has bound its ports, the cannon's derivers are running, and the other services have started their outputs.

- **Before every service is ready**, a service that fails stops the run: the other services are stopped as on SIGTERM, which flushes their outputs, and `xatu run` exits with the error. A wrong config, a port that is taken or a database that cannot be reached is reported at startup instead of being retried.
- **After a service has been ready**, a failure restarts only that service, whether it returned an error or panicked. The other services keep running. The new instance is built from the service's config again once the tasks of the failed instance have stopped, so nothing of the failed instance is kept. Restarts go on until the process stops. The delay before a restart starts at 1s, doubles up to 60s, and is shortened by up to a quarter at random. It starts again from 1s once an instance has run for 10 minutes. Each failure is logged at error level as `Service failed, restarting`, with the `service`, the `error`, the restart `attempt` and the delay before it in nanoseconds as `next_attempt`. `xatu_run_service_restarts_total{service}` counts the restarts.
- **On SIGTERM or SIGINT**, restarts stop and every service flushes its outputs and stops. `xatu run` exits once they have stopped, or after 5 minutes.

## Migrations

`xatu migrate clickhouse --dsn <dsn>` applies the embedded schema on its own, for example before starting separate `xatu server` and `xatu cannon` processes that write to ClickHouse. It keeps its state in `schema_migrations_xatu`, the same table the golang-migrate CLI uses for this set.
