# CL object timing intake

This adds receiver/storage support for measurement-spec commit [`31f70ac`](https://github.com/ethDreamer/pq-measurement-spec/commit/31f70ac344840700cafdb9560f91296078236a90), not a client rollout. The shared wire envelope stays `eth.telemetry/0.3`. Existing `pq.*` and legacy SSE records are unchanged.

## Registered events and tables

| EventName | DecoratedEvent type | ClickHouse table |
| --- | --- | --- |
| `eth.cl.context` | `OTEL_CL_CONTEXT` | `otel_cl_context` |
| `eth.cl.object_published` | `OTEL_CL_OBJECT_PUBLISHED` | `otel_cl_object_published` |
| `eth.cl.object_received` | `OTEL_CL_OBJECT_RECEIVED` | `otel_cl_object_received` |
| `eth.cl.object_processed` | `OTEL_CL_OBJECT_PROCESSED` | `otel_cl_object_processed` |
| `eth.cl.object_stage` | `OTEL_CL_OBJECT_STAGE` | `otel_cl_object_stage` |

Sentry registers the converters alongside PQ on its existing OTLP receiver. Existing authentication, bounded admission, partial-success and receiver/processor counters apply. Payloads use `eth.cl.*` attributes; no additional endpoint or general tracing is needed. The server validates canonical records again before accepting alternate DecoratedEvent producers.

The source record is stored as canonical JSON plus typed columns, an explicitly supported contract representation. JSON numbers are decoded losslessly; decimal nanoseconds and builder indices stay strings. The protobuf uses a JSON string rather than protobuf Struct, whose numeric representation would lose integer precision. Context coverage, origin evidence, unavailable reasons and all other schema fields survive even where no separate flattened column exists. `canonical_record_json` is authoritative; convenience columns are derived only after validation. Use full canonical data for capability/origin/clock qualification, not just populated time columns.

Process/sequence/context and object/timing columns are indexed/projected. `builder_index` is Nullable(UInt64), including the valid self-build sentinel `18446744073709551615`. `event_date_time` and optional stage UTC columns use DateTime64(9); monotonic columns use nullable UInt64. Explicit missing markers remain alongside nullable stage values and in the canonical record. A measured zero differs from a missing point. Times beyond Go/ClickHouse signed nanosecond range are rejected, matching the existing receiver's timestamp constraint. Nanosecond representation does not imply nanosecond clock accuracy.

Tables use ReplicatedMergeTree, not replacing rows on event identity. Exact replicated insert retries may be deduplicated, but different payloads with one process/sequence remain queryable conflicts. `payload_hash` hashes the small canonical telemetry record for reconciliation; it does not hash a beacon block or payload. It is not a consensus object ID. Canonical JSON comparisons, rather than the hash alone, are the final conflict authority.

## Receiver-first rollout

1. Coordinate migration numbering: this branch uses **033**; raw timestamp PR1003 reserves032. There is no code dependency, but versioned migration runners cannot apply a newly merged032 after advancing to033. Apply032 before033, or renumber the still-pending timestamp migration above033 before deploying033 first. Do not silently skip a migration. Migration033 creates the original four CL tables. This follow-up adds native stage results in **035**, preserving033 unchanged. Size-provenance PR1007 reserves034; coordinate all pending migrations in numeric order or renumber before deployment, never skip a lower pending migration or rewrite one already applied. Each rollback deletes only its own new tables/data. This PR being open is not evidence that nobody has deployed a branch build.
2. Deploy schemas033 and035 on the target ClickHouse cluster, then compatible event-server/consumoor and sentries. Update explicit event allowlists at every sink with all five names above. Default unrestricted event routes already include them. No changes to existing PQ table routing are required.
3. Publish the generated query package for consumers that use it. Xatu does not automatically deploy a separate generated-query API service. Its consumers must update independently; raw ClickHouse SQL works as soon as rows arrive. The generated query API retains exact `*_unix_nano` fields/filters alongside legacy microsecond aliases. Use the nanosecond fields for these measurements; never filter using both units simultaneously.
4. Enable `--telemetry-events=cl` or `--telemetry-events=pq,cl` only on supporting clients. Keep the existing `OTEL_EXPORTER_OTLP_LOGS_*` endpoint. Unknown event/version pairs in older sentries are acknowledged and discarded, so HTTP/gRPC success is not an acceptance test.
5. Verify all five actual event types are stored, source/process context resolves, origin publication joins to remote receipt, and processing joins preserve later-resolved message IDs. Include failed publication, deferred/reprocessed delivery, decoder error, explicit gaps and self-build envelopes. Check mixed PQ/CL ingestion remains intact.
6. Compare sender generated/drop/export/partial counters, receiver accepted/rejected/unsupported/unavailable, processor drops/export failures, sink freshness, scrape health and source uptime. A successful acknowledgement ends at configured output admission, not durable storage. No missing series should be interpreted as zero loss.

## Query and reconciliation rules

Every query needs a network and bounded `event_date_time` window. Select contexts over a wider interval because an immutable startup context may precede the sample. Retain unresolved references and count them; never inner-join away unobserved work. The source process, not collector host metadata, identifies a clock. Join host Chrony/deployment metadata using the context's deployment reference.

First inspect per-event identity conflicts across all five tables. Use `uniqExact(canonical_record_json)` for each `(process_id,event_seq)`; counts above one are conflicts. Deduplicate only identical full canonical records. Include event name in the diagnostic projection but **not** in the unique source event key: event_seq is shared across enabled families. Cross-family key checks should include PQ tables as well.

Resolve CL contexts on `(process_id,context_id)`, independently from `pq.context`. Multiple context publications with different sequence IDs may carry identical data; compare the canonical `data` object to detect mutation, not whole envelope JSON. Resolve processing to receipt on `(process_id,receipt_id)`. A missing receipt message ID may be resolved by its processing summary; never mutate the original receipt. Conflicting known IDs across attempts are errors. Per-attempt queue time starts at `admitted`, not the original receipt; only subtract mono points from one process.

For Gossipsub publication→receipt joins, require compatible chain genesis root/time, object kind, full topic and gossip-ID rule and value. Then compare decoded object identities and origin evidence. Publication role `originator` alone does not validate operator association: inspect the context/deployment reference and origin evidence. API/self/replay/RPC repair are separate cohorts. Do not match envelopes solely on associated beacon root. Optional signed-envelope identity gaps reduce cross-protocol matching coverage.

Use the bounded offline checker for an exported JSON array of canonical CL records:

```sh
go run ./pkg/sentry/otlp/cl/cmd/check < cl-records.json
```

It permits out-of-order contexts and exact retries, returns unresolved reference counts, and errors on conflicting retries/context/object/message references. Input is limited to 64 MiB/100,000 records. It is a diagnostic analysis tool, not receiver admission state: events are retained while contexts/receipts are still missing. It does not prove clock quality, source hook alignment, origin attribution or network causality. It must not be used to drop incomplete rows during ingestion.

`docs/cl-object-timing-queries.sql` contains bounded coverage/context/receipt queries. Treat the propagation calculation as an explicitly qualified analysis, not a raw join of every publication and receipt. Keep competing publication attempts and ambiguous origins; preserve negative differences and calculate combined clock uncertainty before reporting latency quantiles.

## Validation and regeneration

The test fixtures include published contract shapes/lifecycles and a 32-record Lighthouse Rust recorder→SDK→loopback capture (including 12 native stages), paired with 69 PQ records. The capture exercises actual emitted wire shape; it is not a live network gossip capture or evidence of deployed client hooks. `TestCLMixedFamilyPipeline` traverses real OTLP/gRPC and OTLP/HTTP, converter, DecoratedEvent, validation and column flattening. `TestIntegrationCLStorage` additionally inserts/reads actual ClickHouse rows and checks exact ns predicates, uint64 sentinel and conflict retention. Query tests verify generated protobuf/JSON and nullable zero/missing fields.

```sh
go test ./pkg/sentry/otlp/... ./pkg/server/service/event-ingester/event/... ./pkg/clickhouse/route/otel ./pkg/proto/clickhouse/...
CLICKHOUSE_DSN=clickhouse://127.0.0.1:9000/default \
  go test -tags=integration ./pkg/sentry/otlp/pq -run TestIntegrationCLStorage -count=1
```

The integration DB must have schema033 and an available local cluster configuration. Use an isolated test DB, not a production dataset. New row batches are generated with the repository's chgo-rowgen; read types use released `ethpandaops/clickhouse-proto-gen:0.0.31` with package `clickhouse.v1` (the existing package), followed by Buf generation. Normal repository regeneration commands may regenerate other unchanged tables too; review generated differences separately.

For targeted read-type generation, point the released generator at a local DB already containing033, select only `otel_cl_context,otel_cl_object_published,otel_cl_object_received,otel_cl_object_processed`, use `--package clickhouse.v1 --go-package github.com/ethpandaops/xatu/pkg/proto/clickhouse`, and copy only the four new table outputs. Shared `common.go`/`common.proto` must match existing files. Run the existing Buf config on the four new `.proto` files. This avoids regenerating or renumbering existing PQ types.

The original four CL tables intentionally have the same projection layout. The fifth table has a narrower native-stage projection (stage ID/type, outcome/reason, optional causal refs, required observed clocks). Their full event data remains independently schema-dispatched; a context cannot resolve to PQ or carry a processing payload merely because columns overlap. This is additive storage, not a migration of the legacy SSE schema.

## Native stage results and selector consolidation

Registry **0.6.0** defines `cl` as all five event types. No `cl-readiness` selector exists. The wire envelope remains `eth.telemetry/0.3`. Older four-event binaries accepting `cl` do not establish current readiness coverage. Deploy stage-aware intake, server, sinks/allowlists and schema035 first, then supporting clients; canary `eth.cl.object_stage` through storage before expanding rollout.

`observed_date_time` is the native result UTC (DateTime64(9)), and `observed_mono_ns` is its exact source-process clock. Import, actual DA resolution and logical `newPayload` response are separate facts. Preserve `syncing`/`accepted` as nonfinal EL outcomes, later actual VALID/INVALID as new results, and error/cancelled results. Optimistic import does not imply EL VALID. DA may overlap EL or be gated by it according to the context hook declaration. Do not sum overlapping intervals or infer later forkchoiceUpdated verdict times from newPayload results.

Stage IDs identify actual native results within a source process. Exact export retries retain the same sequence/payload and may be deduplicated; new actual retries have new IDs. Cached observations must not generate a fresh readiness time. Intake cannot prove a producer used a native hook rather than a cached value: client tests and hook declarations remain required.

A stage may arrive before context/receipt/attempt records, or finish more than two slots after a processing terminal. Intake retains it in all cases. The bounded offline checker resolves carried `related_receipt`/`related_attempt` references, counts unresolved parents separately, checks process/node/object/message compatibility and rejects conflicting IDs. Explicit unavailable references are legitimate and remain NULL plus their missing reason; never fabricate a first-receipt association. A new stage context is allowed if its source/network remains compatible. A stage does not reopen processing or start a telemetry-only timeout.

Do not report a universal three-stages-per-envelope success rate: invalid/inapplicable/not-started work may have no result. Label missing by a chosen analysis cutoff as not observed, retain late results, and qualify cohorts with context and telemetry health. Avoid double-counting a stage and an equivalent legacy readiness snapshot.

Stage regeneration (only new output, so existing protobuf tag numbers stay stable):

```sh
# Target an isolated database with migrations033 and035 applied.
go run ./pkg/clickhouse/route/cmd/chgo-rowgen -dsn "$CLICKHOUSE_DSN" \
  -table otel_cl_object_stage_local -type otelClObjectStage -package otel \
  -out pkg/clickhouse/route/otel/otel_cl_object_stage.gen.go
# Released ethpandaops/clickhouse-proto-gen:0.0.31, with the same flags:
clickhouse-proto-gen --dsn "$CLICKHOUSE_DSN" --tables otel_cl_object_stage \
  --out pkg/proto/clickhouse --package clickhouse.v1 \
  --go-package github.com/ethpandaops/xatu/pkg/proto/clickhouse
buf generate --path pkg/proto/xatu/event_ingester.proto
(cd pkg/proto/clickhouse && buf generate --path otel_cl_object_stage.proto)
gofmt -w pkg/proto/clickhouse/otel_cl_object_stage*.go
```

The stage table is entirely new; no existing query fields are renumbered. If regenerating pending timestamp and object-size changes together, retain their published protobuf tags rather than deriving old tags from altered database column order. This follow-up does not edit those independent PRs.
