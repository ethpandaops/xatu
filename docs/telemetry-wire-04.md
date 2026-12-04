# Measurement wire 0.4

The PQ, CL and CL traffic-context log converters accept `eth.telemetry/0.4` and
`eth.telemetry/0.5`. `eth.telemetry/0.3` records are no longer converted: like any
other unknown version they are accepted and discarded, counted as `unsupported`.
Conversion and strict field validation are selected by both event name and
version. Metrics and external infrastructure contracts are unchanged.

The contract is [pq-measurement-spec at 3b9eb6b](https://github.com/ethDreamer/pq-measurement-spec/tree/3b9eb6b7702b2ada8410d137831d7e8492049391).

## Duty timing

- 0.3 retains its original `broadcast_unix_ns`, `proposal_unix_ns` and `late` semantics.
- 0.4 requires `scheduled_publish_unix_ns`, a nominal target, on every scheduled duty.
- 0.4 rejects `late` and the old target names. Publication after the target remains
  a successful publication, not automatically a missed deadline.
- Only `missed_deadline` carries `deadline_unix_ns`. It must identify the actual
  cutoff that caused abandonment, with `reason=deadline` and no publication fields.
- Unknown versions are unsupported, not silently interpreted as either version.

Migration 042 adds nullable nanosecond `scheduled_publish_date_time` and
`deadline_date_time` columns. Historical target columns remain unchanged.
`late` becomes nullable: historical false and true remain distinguishable, while
0.4 stores NULL. New timestamps retain nanoseconds through the native writer and
generated `*_unix_nano` query fields and filters. Do not subtract the legacy
microsecond query fields when measuring nanosecond differences.

Join schedule and completion on node/process plus the referenced duty process,
duty ID and revision. Derive signed publication offset from the published time
minus its nominal scheduled target. Negative, zero and positive offsets are all
meaningful. Do not substitute the target for an unknown abandonment cutoff or
combine different duty revisions.

## Query client compatibility

The generated `OtelPqDutyCompleted.late` query response field changes from scalar
`bool` to `google.protobuf.BoolValue` so 0.4 absence is not reported as false.
Regenerate protobuf query clients and upgrade them with the query service. Old
binary query clients cannot safely read this field across the change. JSON
consumers continue to see booleans for historical values and must tolerate an
absent/null value on 0.4 rows. The ingested Xatu `DutyCompleted` protobuf retains
its original bool field and field number; its envelope version controls whether
that historical value is meaningful. New fields are additive.

## Rollout

1. Apply migration 042, then deploy updated storage writers and query services.
2. Deploy dual-version sentries. Keep 0.3 accepted during client rollout.
3. Upgrade producers to 0.4; restart with a fresh process identity and announce
   their contexts before dependent records. Check receiver rejection and downstream
   queue/drop/export counters.
4. Verify both old and new records remain queryable and missing values remain NULL.

Migration 041 belongs to the separate Brakebear ingestion PR. Coordinate migration
ordering with that PR before deployment; this change does not depend on its event
families. No new Xatu event IDs or DecoratedEvent oneof tags are allocated here.
The existing duty payloads gain fields 14 (scheduled target) and 21 (actual cutoff).

Rollback producers and writers first. The down migration removes the new columns,
but intentionally leaves `late` nullable: converting stored 0.4 absence into false
would invent historical information.

## Verification and fixtures

The spec's 0.4 and 0.5 examples and conformance records, and the Lighthouse SDK
captures (commit `5a37d8b9d889f722406656d0b22ff988846b5ba7`), live in
`crates/sentry/tests/otlp/{pq,cl}`. `crates/sentry/tests/otlp.rs` exports each
record to the receiver over gRPC and checks that valid records become their
`OTEL_*` event at the record time and invalid records are rejected through
partial success. The Lighthouse files contain canonical records reconstructed
from real SDK OTLP requests.

Canonical generation:

```sh
buf generate --path pkg/proto/telemetry/pq
```

`crates/proto` regenerates the Rust types from `pkg/proto` when it builds, and
`crates/clickhouse/rowgen` regenerates the ClickHouse routes from the schema.
