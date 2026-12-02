# Original legacy timestamps

This additive contract preserves information for paired clock analysis. It does
not change any NTP algorithm, discipline a clock, establish Chrony as ground truth,
or turn publication/receipt hooks into proven causal network propagation.

## Contract

`Event.source_time` (new field 4) is optional. It contains the exact timestamp
before this producer's correction, its clock basis, an origin clock/process
identity, optional operator host identity, representation granularity in integer
nanoseconds, and a capture label. `Event.date_time` remains the exact existing
corrected timestamp on the wire. No applied-delta field is necessary: subtract
these exact integer timestamps. A zero difference does not prove that an NTP
sample was available; this patch does not record NTP sample history.

Only `SYSTEM_WALL` asserts an unadjusted originating host wall-clock input.
`EXTERNAL_UNKNOWN` preserves the input but cannot safely be joined to host Chrony
as raw time. `DERIVED` is available for explicit computed times. Missing fields
remain unknown. A process ID identifies a producer instance within a process
lifetime, not a PID. A clock ID may resolve through a versioned deployment
manifest. Never infer the originating host from collector ClientMeta, server
metadata, a remote peer, or a container hostname.

Granularity describes the input representation, not physical clock resolution,
accuracy, an error bound, or the current NTP/Chrony quality. Sentry `time.Time`
inputs use 1 ns representation. Sidecar `timestamp_ms` inputs use 1,000,000 ns;
this patch cannot recover sub-millisecond information already discarded at FFI.
Exact corrected timestamps may nonetheless have sub-millisecond digits because
that is the existing correction algorithm's behavior.

## Capture coverage

- Sentry SSE callbacks preserve the existing callback `time.Now()` before the
  current correction. A block fetched because of an SSE block event retains that
  callback timestamp, as before. This is the Sentry host, not the beacon node's
  original network receipt. Optional YAML `sourceHostId` must identify the Sentry
  host or remain omitted. Sentry's UUID supplies clock/process join identity.
- CL/network trace processing preserves `TraceEvent.Timestamp` for its existing
  timestamp-based routes, including RPC-derived child rows. Callers may provide
  `TraceEvent.SourceClock` (`timestamp.Identity`); without it the input remains
  `EXTERNAL_UNKNOWN`, with unknown precision/owner. The default capture label is
  `trace_input.<event type>`, not a claim about a runtime publication hook. Treat
  the identity object as immutable once submitted. TYSM must explicitly opt in
  only after its runtime timestamp ownership is verified.
- xatu-sidecar preserves an optional original `timestamp_ms` on all 13 handled
  gossip/partial event variants. An omitted/null timestamp does not acquire a
  raw epoch-zero value. Explicit input zero remains distinguishable. Dimhouse
  declares the embedded same-process wall clock through additive config; host
  identity remains optional. Detailed Dimhouse hook documentation lives there.
- The 63 typed tables are listed in `source-time-tables.txt`. Native PQ OTLP
  timestamps, server ingress times, engine-call processing times, unrelated EL
  log/cannon/synthetic timestamps and older historical data are unchanged.

## Storage and queries

Migration 038 appends eight nullable columns to local and Distributed tables:

| Column | Meaning |
|---|---|
| `meta_source_date_time` | Original input, `Nullable(DateTime64(9))` |
| `meta_source_corrected_date_time` | Exact existing Event.date_time, same type |
| `meta_source_time_basis` | `system_wall`, `external_unknown`, `derived`, `unknown` |
| `meta_source_clock_id` | Origin clock mapping identity |
| `meta_source_process_id` | Origin producer/process lifetime identity |
| `meta_source_host_id` | Explicit host identity, NULL when unavailable |
| `meta_source_time_precision_ns` | Input representation granularity, NULL unknown |
| `meta_source_time_capture` | Capture/input hook label |

Old producers leave all columns NULL. Existing `event_date_time` and unsigned
collector drift metadata retain their units and meaning. They must not be used
to reconstruct exact source time. The write path validates the additive contract
before flattening. New source columns are independent of ClientMeta presence.

The typed query API retains its established microsecond fields and adds the
existing generator #51 `*_unix_nano` companions. Use those companions for exact
comparison, including filters; protobuf JSON encodes int64 values as strings.
No float conversions occur. Existing API names, field numbers, types and presence
are checked against a reflection snapshot of release/pq-devnet-1 at `8c57cf1b`
(the merged size-provenance #1007 API). Canonical regeneration uses released
`ethpandaops/clickhouse-proto-gen:0.0.32`, including query fidelity #51 and
stable pagination allocation #52. No local field-renumbering adapter is needed.
Upstream #1007 already moved pagination fields to 300001–300003; this PR
preserves that current upstream contract rather than restoring obsolete tags.
The still-unreleased timestamp additions follow the existing size columns.

Example bounded raw SQL (supply a real network and time window):

```sql
SELECT message_id, meta_client_name,
       toUnixTimestamp64Nano(meta_source_date_time) AS original_ns,
       toUnixTimestamp64Nano(meta_source_corrected_date_time) AS corrected_ns,
       corrected_ns - original_ns AS current_adjustment_ns,
       meta_source_time_basis, meta_source_clock_id, meta_source_process_id,
       meta_source_host_id, meta_source_time_precision_ns, meta_source_time_capture
FROM libp2p_deliver_message
WHERE meta_network_name = {network:String}
  AND event_date_time >= {start:DateTime64(3)}
  AND event_date_time < {end:DateTime64(3)}
LIMIT 10000
```

Join host clock observations only for verified `system_wall` sources, mapped to
that host for the event interval. Compare unadjusted, current-corrected and
Chrony-estimated versions of the *same event*. Keep clock sample freshness,
unsynchronised intervals, clock steps/restarts and source precision as analysis
quality gates. Neither disagreement, lower scatter, fewer negative latencies nor
Chrony root distance by itself demonstrates higher absolute accuracy. Exact
current adjustment is observable here; its source sample/freshness is not.

## Rollout and local validation

Apply the schema first, then new ingest/consumer binaries that retain field 4
across every serialization stage, then producers. Older binary relays may retain
unknown protobuf fields but JSON/projection relays can discard them; verify the
complete path with a canary before assuming preservation. Old producers remain
valid. For rollback, stop/revert new writers before removing columns; historical
source metadata is lost if the down migration is applied. No backfill is implied.

Selectable units: shared contract; storage/native write path plus raw SQL;
Sentry/CL capture; sidecar plus Dimhouse; optional typed query API regeneration.
The query-fidelity and size-provenance prerequisites are merged upstream. A
minimal deployment can use raw SQL and omit the typed-query unit.

Migration 032 is occupied by merged size provenance and migration 037 by
signed client clock correction (#1010). Source-time preservation is migration
038, so it also applies when a deployment has already advanced through 037.
Master and all current release branches were checked before allocating 038.
Pending CL and traffic migrations must independently use later unused numbers;
their earlier 033–036 reservations cannot be applied after 037.

Do not apply earlier draft source-time migrations numbered 032 or 034 alongside
this version. If a private installation applied one, reconcile its ledger and
schema explicitly before upgrade. No previously merged migration is rewritten.

Tests include protocol/JSON round trips, signed/zero correction, unknown/epoch
zero presence, distinct collector/source identity, source precision, immutable
snapshots, concurrent sampling, every old query field, and actual ClickHouse
native inserts followed by generated typed queries. To run the opt-in database
test, point these variables only at an isolated migrated local ClickHouse:

```sh
XATU_SOURCE_TIME_TEST_NATIVE=127.0.0.1:9000 \
XATU_SOURCE_TIME_TEST_HTTP=http://127.0.0.1:8123 \
go test ./pkg/proto/clickhouse -run SourceTime -v
```

The test creates/drops its own UUID-named database and never truncates existing
tables. Local migration checks cover both copies of all 63 target tables, repeated
up, down and reapply. Production deployment and a paired accuracy experiment are
separate work; neither has been performed by this patch.
