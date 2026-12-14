# Xatu

Every Xatu component, in Rust. Components read YAML configs, speak gRPC and HTTP APIs, and write the protobuf events defined in `pkg/proto`.

## Layout

- `crates/proto`: prost, tonic and pbjson code generated from `pkg/proto` (excluding `pkg/proto/clickhouse`). JSON output follows the proto3 JSON mapping.
- `crates/common`: config loading with `${VAR:-default}` expansion (`config::load`), `1h30m`-style duration strings (`duration`), logging, Prometheus metrics, the batch item processor, event filters, and the output sinks (`stdout`, `http`, `xatu`, `kafka`, `s3blobstore`). Other crates register extra sink types with `output::register_sink`.
- `crates/ethereum`: Ethereum code shared by the components: the known networks, devnet metadata, the wallclock, beacon block conversion and the execution-layer RPC bootstrap. Heavy dependencies sit behind features (`beacon-block`, `rpcbootstrap`, `wallclock`), so `common` needs no Ethereum crates.
- `crates/clickhouse`: the `ClickHouse` writer and `Client` (the native protocol through `clickhouse-c-rs` for native DSNs, the HTTP interface through `clickhouse` for `http://` and `https://` DSNs), the generated per-table routes (`rowgen/` regenerates them from the schema and `routes.yaml`) and the `clickhouse` output sink, which the `xatu` binary registers for every component. Consumoor writes through it too.
- `crates/frametx`: decodes EIP-8141 frame transactions (type `0x06`), which alloy's transaction envelopes leave out, for the cannon and mimicry.
- `crates/<component>`: one library crate per component exposing `Args` (clap) and `run(args, log_flags)`, plus `service(..)` for `xatu run`.
- `crates/run`: `xatu run`, several components in one process writing to one `ClickHouse` database. `xatu migrate clickhouse` lives in `crates/clickhouse` (`migration`).
- `crates/xatu`: the single `xatu` binary. Each component is a cargo feature, so `cargo build -p xatu --no-default-features --features sentry` builds one component.
- `pkg/`: the Go client library other projects import (`pkg/proto`, and the `pkg/output` sinks with `pkg/processor` and `pkg/observability`), the Go module `github.com/ethpandaops/xatu/v2` at the repository root.

## Rules

- Prefer maintained crates over hand-written code: Lighthouse's `eth2`, `types` and `slot_clock` for the beacon API, consensus types and wall clock; sigp's `discv5`, `ethereum_ssz` and `tree_hash`; reth and alloy crates for execution-layer types and devp2p; `rdkafka`, `clickhouse`, `clickhouse-c-rs`, `tonic`, `axum`, `reqwest`.
- Config keys, defaults and validation errors, metric names and labels, log messages and fields, and event output are a stable public interface. Deployments, dashboards, alerts and pipelines depend on them, so change them only deliberately, never as a side effect.
- Log lines use the logrus format, in JSON (the default) or text. Attach context fields to every line in a scope with `xatu_common::log_context!(key = value, ..)` and `.in_scope(..)`/`.instrument(..)` (spawn tasks with `.in_current_span()` to keep it); pass list fields as `xatu_common::logging::list(&items)`.
- Add dependencies to `[workspace.dependencies]` in `Cargo.toml` with a pinned minor version and reference them with `.workspace = true`.
- The lint gate is `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings`. No `unwrap`, `expect`, `panic!` or `println!` outside tests; every `#[allow]`/`#[expect]` needs a `reason`.
- No code comments except:
  - legal or license headers;
  - non-obvious behaviour forced by an external dependency, protocol, platform or vendor we cannot change. A surprise in our own code is fixed in the code (rename, extract, add a type, restructure) instead of explained;
  - pragmas, and `#[allow]`/`#[expect]` reasons where the lint is faulty, pedantic or style-only. When the lint catches real bugs, fix the code instead;
  - doc comments that define a public API contract;
  - issue or spec links that explain a constraint the code cannot express.

  Never narrate what code does, record history, dates, people, PR numbers or TODOs, or leave commented-out code. A long justification for a workaround means the code needs fixing. When unsure, delete the comment, and review every diff for comments before committing.
- Tests go through the public interface and assert observable results.
