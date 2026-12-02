# Brakebear host-network observations

This converter ingests `eth.infra.network_context` and `eth.infra.network_samples`
from Brakebear's `brakebear.network/0.1` contract, under `eth.telemetry/0.3`.
It is independent of client gossip metrics and uses the existing OTLP **logs**
receiver. It neither enables a new listener nor changes the metrics endpoint.

## Storage and joins

Each event has its own typed protobuf and table:

| Event | Enum | Table |
| --- | --- | --- |
| `eth.infra.network_context` | `OTEL_INFRA_NETWORK_CONTEXT` | `otel_infra_network_context` |
| `eth.infra.network_samples` | `OTEL_INFRA_NETWORK_SAMPLES` | `otel_infra_network_samples` |

The source envelope is preserved. `host_id` comes from the emitting resource
`host.id`, and the logical source node must be `infra/<host.id>`. Context host
identity must agree. `service_version` is optional emitter metadata, not an
image pin. Image digests, deployment references, boot identity and container /
namespace / service mappings are typed context columns. Sentry metadata remains
in the separate `meta_*` columns. The emitter's wall timestamps are not corrected.
Other arbitrary resource extensions are not persisted by this typed contract.

Rows deduplicate on event identity `(process_id, event_seq)` within the normal
Xatu partition/order key. Query with `FINAL` when retry deduplication matters.
An exact retry must retain the entire original record, including its timestamp.
Conflicting payloads reusing an event identity violate the producer contract:
ReplacingMergeTree selects a row, it does **not** preserve conflict evidence.

Join samples to contexts on `(process_id, context_id)`, checking host identity.
Unknown contexts and incomplete fragments are retained, not silently dropped.
Fragment completeness, source-generation continuity, counter resets, clock-step
interpretation, metric-vector length against its context, and contradictory
context identities must be checked during analysis. The receiver has no join
cache, conflict detector or reconciliation code. A valid row alone does not
certify a complete window or reliable service attribution.

All contract fields are stored as real columns. Nested lists are flattened in
parent order, with explicit `*_count` columns preserving empty children. For
example, `sources_metrics_count[i]` gives the number of metrics belonging to
`sources_id[i]`. Prefix sums give slices into `sources_metrics_name` and the
other parallel metric arrays. The same rule applies to container image digests,
service mappings, TC parameters, classifier rules and observation values.

Counters remain exact UInt64 values, including `18446744073709551615`. Missing
numeric values are SQL NULL and retain their reason in the parallel `*_missing`
column. Zero is an observed zero. Missing strings use an empty value plus their
explicit reason. A nullable metric `width_bits` has NULL and `unknown` when no
width was supplied. Wall/monotonic readings are exact nanoseconds. Event time is
DateTime64(9), other clock points are exact UInt64 nanosecond columns.

## Deployment order

1. Apply migration `041_otel_infra_network` on the target database/cluster.
2. Deploy this version to Xatu servers and query consumers so they know both
   event types and tables. Regenerate dependent consumers if they embed protos.
3. Deploy this version to pilot sentries with their existing OTLP logs receiver
   enabled. Permit **both** event enums in output allowlists.
4. Pin the Brakebear observation build and enable the pilot only after storage
   and receiver readiness are confirmed. The proposed pq-devnets pilot forwards
   host loopback port 14317 to sentry gRPC port 4317. Keep this private.
5. Check contexts, fragments, mappings and actual read intervals in storage.
   Monitor unsupported/rejected records, output admission failures, downstream
   processor drops, and Brakebear exporter failures. Receiver admission does not
   imply durable ClickHouse storage.

No client traffic event is mirrored or reconciled here. No client CLI changes
are required by this PR. The pilot remains independently opt-in.

## Validation

The checked-in capture was emitted by the Brakebear observer implementation
used for ethpandaops/brakebear#37. Tests cover both captured OTLP protobuf
requests, typed protobuf round trips, unsigned maxima, NULL versus zero,
malformed records and actual ClickHouse insertion/readback with retry collapse.

Run unit tests:

```sh
go test ./pkg/sentry/otlp/infra ./pkg/sentry/otlp ./pkg/clickhouse/route/otel
```

Against an **already migrated disposable database**:

```sh
XATU_INFRA_TEST_CLICKHOUSE=127.0.0.1:9000 go test ./pkg/sentry/otlp/infra -run TestClickHouseBrakebearRoundTrip -count=1
```

Generated code uses `buf generate`, `make clickhouse-routes` and
`make .proto-clickhouse` (clickhouse-proto-gen 0.0.32). Handwritten conversion and
migration code is separate from generated protobuf/query/row-encoder changes.
