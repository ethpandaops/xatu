# Decoded gossip object size provenance

`message_size` remains unchanged for existing consumers. Dimhouse previously used
an inbound compressed-size cache and silently substituted the decompressed size
on a cache miss. That field alone cannot distinguish either encoding, including
historical rows. Never backfill the new columns from it.

For decoded beacon blocks, aggregates and execution payload envelopes, additional
client metadata may now carry `message_size_provenance`:

| Protobuf/JSON field | ClickHouse column | Meaning |
| --- | --- | --- |
| `compressed_bytes` | `message_size_compressed Nullable(UInt32)` | Length of the inbound Snappy-compressed message **payload**, if captured in the existing cache. |
| `uncompressed_bytes` | `message_size_uncompressed Nullable(UInt32)` | Length of the corresponding decompressed SSZ payload, before decoding. |
| `source` | `message_size_source LowCardinality(String)` | `snappy_cache` means the legacy size came from the compressed-size cache; `decompressed_fallback` means it used the decompressed payload length. Empty means provenance was not supplied. |

Neither length includes protobuf/RPC, libp2p framing, transport headers or duplicate
copies. These are decoded-object observations, not complete traffic accounting.
A cache entry is keyed by topic and decompressed content: this is the length of a
matching cached compressed representation, not a guaranteed copy-specific wire
measurement. The cache may miss (including eviction), so compressed length is
nullable. This change does not add compression, hashing, decoding or cache work.

Unknown is NULL/missing; measured zero is zero. Older producers omit the entire
provenance object. Other producers must not assert `snappy_cache` without the same
capture semantics. Explicit lengths exceeding UInt32 are left unavailable, not
wrapped. The three tables retain their existing roots, slots, node and message
identities for joins.

## Rollout and independent changes

1. Apply migration `034_message_size_provenance` to local and distributed tables
   before deploying Xatu writers/query services generated with these columns.
2. Deploy Xatu with the ingestion protobuf and storage/query updates.
3. Build/release xatu-sidecar with this protobuf and the JSON conversion, then pin
   that actual release in Dimhouse. Deploy the matching Dimhouse producer last.
4. Verify non-NULL lengths and source coverage per collector and table. Mixed old
   and new collectors are expected to produce unknown rows.

The patch has **no code dependency** on dual timestamp PR #1003 or CL timing PR
#1004. Migration numbers 032 and 033 are already reserved by those PRs. Coordinate
migration order before applying 034: applying a higher migration first can prevent
an ordinary ordered runner from applying lower pending migrations. Renumber before
any deployment if this must ship first. Do not modify an already deployed migration.

The ingestion protobuf uses a new nested message and unused additional-data tags.
The query generator assigns fields by database ordinal, which is unsafe for
parallel additions. After regenerating these three query schemas, run
`scripts/fix-gossip-size-query-tags.py` before `buf generate` in
`pkg/proto/clickhouse`. It preserves existing pagination tags and assigns size
fields 1001–1003. Tests pin these assignments. When combining parallel schema
changes, keep all existing query tags, including these, stable; do not accept a
blind regeneration that reuses them.

## Analysis examples

Prefer decompressed size for object-content comparisons and explicitly compressed
size for compressed payload comparisons. Do not combine `message_size` across
sources as if it had one encoding.

```sql
SELECT meta_client_name, message_size_source, count() AS observations,
       count(message_size_compressed) AS known_compressed,
       count(message_size_uncompressed) AS known_uncompressed
FROM libp2p_gossipsub_beacon_block
WHERE meta_network_name = 'pq-devnet-1'
  AND event_date_time >= now() - INTERVAL 1 HOUR
GROUP BY meta_client_name, message_size_source;
```

For an existing head/root join, join the head's `block` root to this table's
`block`, retaining collector identity and time-window restrictions. Select
`message_size_compressed`, `message_size_uncompressed`, and `message_size_source`
from the matched object row. Aggregates must retain their full vote identity;
envelopes retain the beacon root and existing envelope fields. Multiple receipts
are multiple observations, not additional bytes of a unique object's content.

## Verification

The route and sidecar tests cover legacy omission, cache hit, cache miss, measured
zero and protobuf round trips for all three events. The optional database test
checks actual ClickHouse NULL/zero/nonzero values through generated queries,
row scanning and protobuf serialization:

```sh
XATU_TEST_CLICKHOUSE_ADDR=127.0.0.1:9000 \
  go test ./pkg/proto/clickhouse -run TestMessageSize -v
```

Use a disposable database with the migrations applied; the test inserts uniquely
labelled rows into the three tables. No existing data is deleted.
