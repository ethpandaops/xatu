# Client bandwidth and infrastructure ingestion

These independent, opt-in families use the existing OTLP logs receiver:

| Source | Event | ClickHouse table |
| --- | --- | --- |
| Client bandwidth profile | `eth.cl.traffic_context` | `otel_cl_traffic_context` |
| Client bandwidth profile | `eth.cl.traffic` | `otel_cl_traffic` |
| Brakebear network observation | `eth.infra.network_context` | `otel_infra_network_context` |
| Brakebear network observation | `eth.infra.network_samples` | `otel_infra_network_samples` |

The client profile is pinned to [pq-measurement-spec fd888227](https://github.com/ethDreamer/pq-measurement-spec/blob/fd8882275626cbcf743ec0fd12d4529c0964b516/BANDWIDTH.md). Its schema and conformance fixtures are vendored unchanged. The infrastructure schema and fixtures implement `brakebear.network/0.1`; they are a distinct contract, not client telemetry. Both use `eth.telemetry/0.3`. Unknown outer versions/event names and unknown infrastructure contract versions are counted as unsupported. Malformed supported records are rejected through OTLP partial success. Unknown contract versions require source metadata availability before the converter can classify them.

## Storage and validation

HTTP/protobuf and gRPC share the converter and admission path. Shape/local consistency is checked at ingress and again at the decorated-event server boundary. Validation limits are 256 KiB per canonical record (512 KiB for infrastructure contexts), 32 KiB source resources, 32 nested levels and 100,000 attribute values. The existing receiver additionally bounds request bytes. Schemas bound descriptor/source/fragment/vector counts. Decimal UInt64 strings remain exact; missing values are nullable arrays with separate reasons, never synthetic zeros. Raw wall-clock nanoseconds, monotonic clocks, source process identity, context generations and clock-discontinuity markers are retained without correction.

Every row stores canonical source JSON plus typed columns. The JSON preserves the complete source graph, classifier/configuration provenance and poll summaries; typed arrays support common window, byte, counter and read-status queries. `source_resource_json` preserves the producer's resources separately from the Sentry's `meta_*` fields. In particular, the collector's host or software is not substituted for Brakebear's. Do not put secrets into producer resource attributes.

Before exporting canonical records for analysis, also flag multiple `payload_hash` values for the same `(process_id, event_seq)`: the hash covers source resources as well as the normalized record. The JSON-only reconciliation helper cannot inspect resource attributes omitted from its input.

Contexts may arrive after samples. Valid standalone samples are stored without waiting for context. ClickHouse keeps retries and conflicting records; it does not silently overwrite them. Analysis must deduplicate exact `(process_id, event_seq)` retries and check conflicts and references before using values. Include the referenced context records, even when they precede the analysis window.

### Bounded reconciliation

The library's `Reconcile` and command below validate a bounded, order-independent export: immutable contexts, effective intervals, mirror references, source mappings/generations, read boundaries, counter resets, fragment ownership and completeness. It reports unresolved contexts and missing fragments. A relational conflict returns an error: quarantine that selection and investigate, rather than treating it as valid data. This is an explicit analysis operation, **not** a background service or receiver-global cache; no live unresolved-context gauge is claimed.

```sh
go run ./pkg/sentry/otlp/traffic/cmd/reconcile < records.json
```

`records.json` is a JSON array of canonical normalized source records, at most 10,000 records and 64 MiB. Query a bounded process/window selection and include its contexts. Infrastructure joins use the source process/context identity. Host boot, namespace and source generation delimit counter continuity; do not calculate deltas across reset generations. Gauge values may decrease. Shared namespaces must not be charged once per service. Configuration readback does not establish a provider cap; unknown provider limits remain unknown.

### Aggregate canonical source

When both bandwidth and legacy `pq.aggregate_traffic` are exported, **never add both**. `CanonicalAggregates` (also run by the command) uses a valid new complete-payload bucket first. Legacy fallback requires an explicit mirror declaration, matching PQ context and chain, process, origin, bucket width, compression, copy basis and a complete declared topic set. Any missing topic prevents fallback; matching complete mirrors that disagree cause an error. Unsupported/unknown remains unknown. The output labels its source and uses decimal strings for bytes/counts.

Legacy PQ records supplied to this helper must already have passed the existing PQ converter. To reconstruct them from PQ tables, preserve their normalized source envelope and field types. This PR does not retrofit canonical JSON onto the existing PQ tables or install a materialized canonical view. Native ClickHouse consumers can apply the same rule with the context/topic/window keys; do not infer mirror compatibility from similar totals.

## Query precision

Generated query models use clickhouse-proto-gen **0.0.32**. DateTime64(9) fields have exact nanosecond fields/filters. Nullable array elements use the generated null masks: a mask is part of the value, not optional metadata to discard. Tests cover NULL, zero, MaxUInt64 and sub-microsecond timestamp/filter differences. Consumers must use these updated generated types and select the nanosecond fields. Regenerating only these four tables avoids changing tags on existing datasets.

## Rollout

1. Check migration numbering against other pending branches; this change allocates **036** and new event enums **170–173**, after the pending CL allocation. Never rename or rewrite an already applied migration.
2. Apply migration 036 to ClickHouse (including local/distributed tables) and deploy server, sink and query consumers with these variants/types. Update relevant allowlists and storage permissions.
3. Deploy the updated Sentry OTLP receiver and enable its existing HTTP/gRPC logs endpoints with the deployment's authentication, routing and limits. Reuse existing OTLP health scraping.
4. Enable bandwidth on selected clients and infrastructure observation on the matching hosts. This PR does not configure clients, start Brakebear, alter shaping, enable traces or choose experimental bandwidth limits.
5. Verify context/sample joins, exact values, missingness, namespace attribution and clock flags in storage. Monitor unsupported/rejected/admitted/filtered/unavailable/incomplete outcomes and downstream processor drops/export failures. Receiver admission is not a durability guarantee. Batch partial successes must not be retried as whole batches.
6. Run bounded reconciliation before deriving traffic rates, and validate byte boundaries before comparing client payload bytes with kernel/transport counters.

This implementation is independently based on `release/pq-devnet-1`; it does not require the unmerged raw-timestamp or CL lifecycle PRs. Those changes have separate event shapes and must retain their reserved protobuf numbers when combined. Deployment and query-service exposure remain operator work; passing fixture tests is not proof the new sources are live.

## Validation and generation

Tests include the published valid/invalid client cases, infrastructure relational conformance cases and real SDK exports. Lighthouse captures come from implementation `bc35acd80794ac95866d884f695ec390ab475fba` (measurement library `e132621dab1ee41f29f2b98e155d210b4bc7a54c`); they cover mirror windows, contention missingness and bandwidth-only partial bodies/metadata. Brakebear protobuf captures were produced from a disposable Linux namespace with real HTB/qdisc/classifier readback, not handwritten OTLP fixtures.

```sh
go test ./pkg/sentry/otlp/... ./pkg/clickhouse/route/otel ./pkg/proto/clickhouse ./pkg/server/service/event-ingester/event
go test -race ./pkg/sentry/otlp/... ./pkg/clickhouse/route/otel
# An isolated ClickHouse with migration 036 applied and cluster_2S_1R/macros configured:
CLICKHOUSE_DSN=clickhouse://default:@127.0.0.1:9000/default \
  go test -tags integration ./pkg/sentry/otlp/pq -run TestIntegrationTraffic
```

Proto source, schema/SQL and handwritten code are separated from generated artifacts in the commits. Generate telemetry/Xatu protobufs with the repo's Buf config; generate route batches with `cmd/chgo-rowgen`; generate the four new query tables with clickhouse-proto-gen 0.0.32 against migration 036, using package `clickhouse.v1`, then Buf-generate their protobufs. Preserve existing query tag assignments.
