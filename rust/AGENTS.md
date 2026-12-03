# Xatu (Rust)

A Rust implementation of every Xatu component. It reads the same YAML configs, speaks the same gRPC and HTTP APIs, and writes the same protobuf events (`pkg/proto`) as the Go implementation it replaced, so either can replace the other. The Go implementation is no longer in this repository; `bench/` builds it from the version pinned in `bench/go.mod`.

## Layout

- `crates/proto`: prost, tonic and pbjson code generated from `../pkg/proto` (excluding `pkg/proto/clickhouse`). JSON output matches Go's `protojson`.
- `crates/common`: config loading with `${VAR:-default}` expansion (`config::load`), Go duration strings (`duration`), logging, Prometheus metrics, the batch item processor, event filters, and the output sinks (`stdout`, `http`, `xatu`, `kafka`, `s3blobstore`). Other crates register extra sink types with `output::register_sink`.
- `crates/clickhouse`: the `ClickHouse` writer and `Client` (the native protocol through `clickhouse-c-rs` for native DSNs, the HTTP interface through `clickhouse` for `http://` and `https://` DSNs), the generated per-table routes (`rowgen/` regenerates them from the schema and `routes.yaml`) and the `clickhouse` output sink, which the `xatu` binary registers for every component. Consumoor writes through it too.
- `crates/<component>`: one library crate per component exposing `Args` (clap) and `run(args, log_flags)`, plus `service(..)` for `xatu run`.
- `crates/run`: `xatu run`, several components in one process writing to one `ClickHouse` database (Go's `pkg/run`). `xatu migrate clickhouse` lives in `crates/clickhouse` (`migration`).
- `crates/xatu`: the single `xatu` binary. Each component is a cargo feature, so `cargo build -p xatu --no-default-features --features sentry` builds one component.
- `bench/`: Go versus Rust benchmark scenarios, mocks and tooling, a separate Go module whose Go baseline is pinned in `bench/go.mod` (see `bench/README.md`).

## Rules

- Prefer maintained crates over hand-written code: Lighthouse's `eth2`, `types` and `slot_clock` for the beacon API, consensus types and wall clock; sigp's `discv5`, `ethereum_ssz` and `tree_hash`; reth and alloy crates for execution-layer types and devp2p; `rdkafka`, `clickhouse`, `clickhouse-c-rs`, `tonic`, `axum`, `reqwest`.
- Config files are the Go configs, unchanged. Field names, defaults and validation errors follow the Go structs.
- Metric names and labels follow the Go implementation.
- Log lines follow Go's logrus output. Attach Go's `log.WithField(..)` context with `xatu_common::log_context!(key = value, ..)` and `.in_scope(..)`/`.instrument(..)` (spawn tasks with `.in_current_span()` to keep it); pass Go slice fields as `xatu_common::logging::list(&items)`.
- Add dependencies to `[workspace.dependencies]` in `Cargo.toml` with a pinned minor version and reference them with `.workspace = true`.
- The lint gate is `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`. No `unwrap`, `expect`, `panic!` or `println!` outside tests; every `#[allow]`/`#[expect]` needs a `reason`.
- No code comments except doc comments on public API contracts and notes on behaviour forced by an external protocol or dependency.
- Tests go through the public interface and assert observable results.
