# Go versus Rust parity checks

`config.py <component> <config.yaml>...` compares the effective config each implementation builds from the same file: Go through `goconfig` (defaults applied and nested `RawMessage` blocks resolved to their typed configs, as the Go constructors do), Rust through the crate's `parity_config` example. It also expands the first config to every key Go knows and feeds that back to both, so a key Rust ignores shows up as `IGNORED by Rust`. Durations are compared in seconds, and `null`, `[]`, `{}` and `""` count as equal.

`runtime.py <component>` runs the component's benchmark scenario under both implementations, then compares the HTTP endpoints (status per path on `metricsAddr`, `probeAddr`, `pprofAddr`), the shutdown exit code, every metric family after load (type, help, label names, histogram buckets, and label values Go has that Rust lacks), and the log lines (messages only one side logs, and differing field sets per message). Go and Prometheus runtime families (`go_*`, `process_*`, `promhttp_*`) are listed separately.

The Go side is the Go baseline pinned in `bench/go.mod` (see `bench/README.md` for the version and how to move it): `goconfig` and the `<go-binary>` the scripts take are built from that module, not from this repository's root. Build the Go binary and dumpers first:

```sh
(cd bench && CGO_ENABLED=1 go build -o /tmp/bin/xatu-go github.com/ethpandaops/xatu)
(cd bench && go build -o /tmp/bin/goconfig ./parity/goconfig)
(cd bench && go build -o /tmp/bin/goconfig-clmimicry ./parity/goconfig/clmimicry)
```

A Rust crate supports the config check by exposing `parity_config(path) -> Result<(serde_json::Value, Vec<String>)>` (effective config with `Serialize`, plus `xatu_common::parity::ignored_keys`) and an `examples/parity_config.rs` that prints it with `xatu_common::parity::print`.

`migrate.sh <go-binary> <rust-binary>` runs `xatu migrate clickhouse` from each implementation into its own fresh database on the docker-compose ClickHouse cluster, then compares every table's `SHOW CREATE TABLE` (database name normalised), the `schema_migrations_xatu` history, and a rerun of each binary on the other's database, which must apply nothing.

`cannon-coordinator.sh <go-binary> <rust-binary>` runs each implementation's cannon with `coordinator.type: clickhouse` against the cannon scenario's synthetic beacon node, each from an empty database, then compares the events delivered, the `cannon_location` table and every decoded location, and runs each implementation on the other's database, which must deliver nothing and leave the positions unchanged.

`discovery-coordinator.sh <go-binary> <rust-binary>` runs each implementation's discovery with `coordinator.type: clickhouse`, `p2p.config.networkIds` and a network override against the discovery scenario's network A, each into its own migrated database with a `clickhouse` output, then compares the `discovery_node_record` table, the records found and connected, and the `node_record_execution` and `node_record_consensus` rows.

`clickhouse-output.sh <go-binary> <rust-binary>` runs each implementation's cannon against the cannon scenario's synthetic beacon node with a `clickhouse` output, Go into `default` and Rust into `devnets`, then compares the distinct rows of every `canonical_*` table on both nodes (ignoring `updated_date_time`, `event_date_time` and `meta_client_id`) and counts rows each side wrote more than once. Both outputs set `insert_quorum: 0`, as `run.sh` does for the compose cluster.

Go always writes over the native protocol. In `clickhouse-output.sh`, `cannon-coordinator.sh` and `discovery-coordinator.sh`, `RS_DSN=http://localhost:8123` makes Rust's outputs and coordinators use the HTTP interface instead (default `clickhouse://localhost:9000`).

`validators-memory.sh <go-binary> <rust-binary>` runs each implementation's cannon with only the `beaconValidators` deriver against the beacon-chain mock with `VALIDATORS` validators (default 1,740,000, about Hoodi's count), backfilling `EPOCHS` epochs (default 4) through a `clickhouse` output into `default` on the compose cluster with a clickhouse coordinator, and prints each one's peak RSS, sampled every 0.5 s, once every row reached all three validators tables. `MALLOC_CONF` is passed to the Rust binary as `_RJEM_MALLOC_CONF`.

`run.sh <go-binary> <rust-binary>` runs `xatu run` from each implementation with server, cannon, sentry, relay-monitor and discovery services against the scenario mocks, each into its own fresh database that `xatu run` migrates, then compares the tables written (row counts, client names and whether `meta_client_clock_drift` is NULL, zero or set), the canonical blocks, the coordinator tables, the `xatu_*` and `grpc_*` metric families on the shared metrics address, and the log messages per service.
