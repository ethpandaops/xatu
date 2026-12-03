# Go versus Rust benchmarks

Each directory in `scenarios/` drives one component with the same config for both implementations.

| File | Contract |
| --- | --- |
| `config.yaml` | Config used unchanged by the Go and Rust binaries. |
| `up.sh` | Starts mocks and dependencies. Idempotent. |
| `ready.sh` | Exits 0 once the component under test is ready; used to time startup. |
| `idle.sh` | Puts the mocks into idle mode. |
| `load.sh <seconds>` | Drives maximum sustainable load, then prints one JSON line: `{"events", "throughput_eps", "latency_ms": {"p50", "p95", "p99"}, "notes"}`. |
| `load.sh <seconds> <rate>` | With a second argument, offers that fixed rate (in the unit the scenario reports) instead of maximum load, and reports the same JSON, including `dropped` when the component drops events. Used by `limit.py`. |
| `down.sh` | Stops everything `up.sh` started. |
| `bin.json` | Optional per-implementation binary override, for components without a Go command. |

## Go baseline

The Go implementation is no longer in this repository. The Go side of every benchmark, parity and fault script is `github.com/ethpandaops/xatu` at the version pinned in `go.mod` (currently `v1.37.0`, the Go code as it was when it was removed from this repository), listed there as a `tool`. Mocks and tools that import Go packages (`pkg/proto`, `pkg/clmimicry`, the Go configs) use the same version. Build the Go binary from this module:

```sh
(cd bench && CGO_ENABLED=1 go build -ldflags "-s -w" -o /tmp/bin/xatu-go github.com/ethpandaops/xatu)
```

To compare against another Go version, move the pin to a tag or commit that still contains the Go commands, then rebuild:

```sh
cd bench
go get -tool github.com/ethpandaops/xatu@<tag-or-commit>
go mod tidy
go build ./... && go vet ./...
```

Releases after the Go implementation was removed only ship `pkg/proto` and `pkg/clmimicry` and cannot be the baseline.

## Run

From the repository root:

```sh
cargo build --release -p xatu
(cd bench && CGO_ENABLED=1 go build -ldflags "-s -w" -o /tmp/bin/xatu-go github.com/ethpandaops/xatu)
./bench/run.py server sentry --idle 60 --load 60
./bench/sizes.sh
```

`run.py` starts the component, times readiness, samples CPU and RSS from `/proc` once a second over the idle and load windows (including child processes), and writes `results/<timestamp>/results.json` plus each run's log.

`tools/sink` is a counting HTTP sink for the `http` output: `GET /stats` returns event counts, rate and latency (receive time minus `event.date_time`, from a uniform sample of up to 2M events), `GET /count` returns only the event count and is cheap enough to poll, `POST /reset` clears them.

`limit.py <component> --rates r1,r2,...` steps offered load for each implementation, 60 s per step, and stops after two consecutive saturated steps. A step is saturated when achieved throughput is under 95% of offered, any event is dropped, the component exits, or p99 exceeds `--max-p99-ms`. It writes `limit.json` with every step's throughput, latency, CPU and RSS, plus the highest sustained rate per implementation. `--restart` starts a fresh component for every step, for components whose state grows with the load they have seen (such as relay-monitor's 13-minute duplicate-bid cache).
