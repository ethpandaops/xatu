# Original payload vote in decoded gossip aggregates

The `LIBP2P_TRACE_GOSSIPSUB_AGGREGATE_AND_PROOF` event historically exposes
`data.index` as the committee index derived from committee bits. For Gloas/PQ,
the original `AttestationData.index` instead carries the payload vote. That
value must be retained separately when comparing otherwise agreeing votes.

The event now adds `data.original_data_index` (`google.protobuf.UInt64Value`,
field 6 of `AttestationDataV2`). It contains the exact original uint64 for
Gloas and PQ inputs. Valid payload votes are 0 or 1. Other decoded values are
preserved, not normalized to a boolean or silently rejected by collection.
Electra and earlier inputs leave this field absent. Existing `data.index`
and ClickHouse `committee_index` retain their previous meanings.

Migration 029 adds `attestation_data_index Nullable(UInt64)` to
`libp2p_gossipsub_aggregate_and_proof_local` and its Distributed table. The
column is NULL for pre-Gloas input, events from older collectors, and
historical rows. Never coalesce NULL to zero when grouping payload votes:
zero is a known vote, whereas NULL means unavailable. Already discarded
votes cannot be recovered from the committee index.

Example query (add the desired network/time filters):

```sql
SELECT slot, committee_index, attestation_data_index, count()
FROM libp2p_gossipsub_aggregate_and_proof
GROUP BY slot, committee_index, attestation_data_index
ORDER BY slot, committee_index, attestation_data_index
```

This column alone is not a complete vote identity. Analyses grouping agreeing
votes must also use the existing block root and source/target checkpoints.

## Rollout

Apply migration 029 before deploying the updated ClickHouse writer or typed
query API. Update the collector, server and consumer together so the new
field survives any JSON conversion as well as protobuf transport. An old
collector remains readable, but its new column will be NULL. No client
changes or additional gossip subscriptions are needed for this fix.

Roll back writers/readers before the down migration. Dropping the column
also drops newly retained vote data. This change does not backfill history.

## Regeneration and compatibility

The insert batch is generated from the migrated local table with the
repository's `pkg/clickhouse/route/cmd/chgo-rowgen` tool. The read schema,
query builder and row mapper use `ethpandaops/clickhouse-proto-gen:0.0.29`
against the migrated Distributed table, followed by the pinned Buf plugins.
The event protobuf and VT implementation use the repository root Buf config.

Two existing read-generator limitations require compatibility adjustments
when regenerating this table:

- Keep `attestation_data_index` at field 51 in the response and field 44 in
  the list request. Keep existing pagination tags (`page_size` 41,
  `page_token` 42, `order_by` 43); the generator otherwise shifts them.
- Keep protobuf descriptor names spelled `Libp2p...`, but keep public Go
  identifiers spelled `Libp2P...`, matching the committed read API. After
  Buf generation, normalize `Libp2p` to `Libp2P` in this table's `.pb.go`
  identifiers/text only; do not change the protobuf schema or descriptor
  bytes. The pinned ClickHouse generator already uses `Libp2P` in its Go
  query builder and row mapper.

These are compatibility constraints of the existing generator, not a
change to wire naming. The tests pin them. A broad unreviewed `make proto`
regeneration can still overwrite these adjustments; a general generator
compatibility fix is outside this focused change.

## Validation

```sh
go test ./pkg/clmimicry ./pkg/clickhouse/route/libp2p \
  ./pkg/proto/eth/v1 ./pkg/proto/clickhouse \
  ./pkg/server/service/event-ingester/event/libp2p
```

The regression exercises real fork dispatch, protobuf/VT/JSON transport,
and ClickHouse flattening for 0, 1 and malformed values, with pre-Gloas NULL.
An isolated ClickHouse migration check also verifies an old row stays NULL,
new zero remains distinct from NULL, and the maximum uint64 is not truncated.
