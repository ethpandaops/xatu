# Create New Sentry Event Command

This command provides a step-by-step template for adding a new event type to the xatu sentry pipeline with complete end-to-end data flow. Every component is the Rust `xatu` binary under `rust/` (read `rust/AGENTS.md` for the crate layout and lint rules); the `.proto` files in `pkg/proto` are shared by the Rust crates and the remaining Go packages.

## Usage
```bash
# Replace {EVENT_NAME} with your actual event name in SCREAMING_SNAKE_CASE (e.g. FAST_CONFIRMATION),
#   {event_name} in snake_case, {EventName} in CamelCase
# Replace {event_topic} with the beacon API SSE topic (e.g. "fast_confirmation", "voluntary_exit")
# Replace {API_VERSION} with the API version (e.g., "v1", "v2"); {ApiVersion} is "V1", "V2"
```

## Prerequisites
- Understand the beacon API specification for your event
- Identify the event trigger condition (when it should fire)
- Know the data structure fields required
- Check whether Lighthouse's `eth2::types::EventKind` already decodes the topic (it decides between the typed and raw subscription paths in step 8)

## Step-by-Step Implementation

### 1. Define Protobuf Schema
**File**: `pkg/proto/eth/{API_VERSION}/events.proto`

Add your event message:
```protobuf
message Event{EventName} {
  google.protobuf.UInt64Value slot = 1 [ json_name = "slot" ];
  // Add other fields based on beacon API spec
  string field_name = 2 [ json_name = "field_name" ];
  repeated string array_field = 3 [ json_name = "array_field" ];
}
```

### 2. Update Event Enum
**File**: `pkg/proto/xatu/event_ingester.proto`

Add to Event enum (use next available number):
```protobuf
BEACON_API_ETH_{API_VERSION}_EVENTS_{EVENT_NAME} = {NEXT_NUMBER};
```

### 3. Add DecoratedEvent Field
**File**: `pkg/proto/xatu/event_ingester.proto`

Add to DecoratedEvent oneof:
```protobuf
xatu.eth.{api_version}.Event{EventName} eth_{api_version}_events_{event_name} = {NEXT_FIELD_NUMBER}
    [ json_name = "BEACON_API_ETH_{API_VERSION}_EVENTS_{EVENT_NAME}" ];
```

### 4. Add Additional Metadata
**File**: `pkg/proto/xatu/event_ingester.proto`

Add the additional data message inside `message ClientMeta` (next to `AdditionalEthV1EventsFastConfirmationData`) and its field in the `additional_data` oneof:
```protobuf
message AdditionalEth{ApiVersion}Events{EventName}Data {
  EpochV2 epoch = 1;
  SlotV2 slot = 2;
  PropagationV2 propagation = 3;
  // Add event-specific metadata
}

// In ClientMeta oneof additional_data:
AdditionalEth{ApiVersion}Events{EventName}Data eth_{api_version}_events_{event_name} = {NEXT_NUMBER}
    [ json_name = "BEACON_API_ETH_{API_VERSION}_EVENTS_{EVENT_NAME}" ];
```

### 5. Generate Protobuf Code
```bash
buf generate
```

This regenerates the Go bindings (`*.pb.go`), which `pkg/clmimicry`, `pkg/output` and `pkg/clickhouse` still compile against. The Rust bindings need no command: `rust/crates/proto/build.rs` compiles every `.proto` in `pkg/proto/{eth/v1,eth/v2,libp2p,libp2p/gossipsub,mevrelay,noderecord,xatu}` with prost, tonic and pbjson on the next `cargo build`. Only a new proto directory needs adding to that list and to the modules in `rust/crates/proto/src/lib.rs`.

The generated Rust names used below are:

| Proto | Rust (`xatu_proto::xatu::...`) |
|---|---|
| enum value `BEACON_API_ETH_{API_VERSION}_EVENTS_{EVENT_NAME}` | `event::Name::BeaconApiEth{ApiVersion}Events{EventName}` |
| `DecoratedEvent` oneof field | `decorated_event::Data::Eth{ApiVersion}Events{EventName}` |
| `Event{EventName}` | `eth::v1::Event{EventName}` (imported as `ev1`) |
| `ClientMeta` oneof field | `client_meta::AdditionalData::Eth{ApiVersion}Events{EventName}` |
| additional data message | `client_meta::AdditionalEth{ApiVersion}Events{EventName}Data` |

### 6. Decode and Decorate the Event in the Sentry
**File**: `rust/crates/sentry/src/events.rs`

Each event has a conversion function that turns the beacon API payload into a `Converted` (event name, `Data` payload and client `AdditionalData`); `events::decorate` later wraps it in a `DecoratedEvent` with a fresh UUID, the corrected timestamp and the client meta. The `Wallclock` (`rust/crates/sentry/src/wallclock.rs`) builds the `SlotV2`, `EpochV2` and `PropagationV2` values.

If Lighthouse has no type for the payload, add a `Deserialize` struct. Beacon API numbers are quoted strings, so use the `quoted_u64`/`opt_quoted_u64` helpers. Add a `dedup_key` when the raw JSON is not a stable duplicate key (`FastConfirmation` and `RawAttestation` are examples):
```rust
#[derive(Debug, Deserialize)]
pub(crate) struct {EventName} {
    #[serde(deserialize_with = "quoted_u64")]
    pub(crate) slot: u64,
    pub(crate) block: Hash256,
    // Add other fields based on beacon API spec
}

impl {EventName} {
    pub(crate) fn dedup_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        (self.slot, self.block).hash(&mut h);
        h.finish()
    }
}
```

Add the conversion function. Import `AdditionalEth{ApiVersion}Events{EventName}Data` in the `client_meta::{..}` list at the top of the file:
```rust
pub(crate) fn {event_name}(w: &Wallclock, now: SystemTime, e: &{EventName}) -> Converted {
    Converted {
        name: Name::BeaconApiEth{ApiVersion}Events{EventName},
        data: Data::Eth{ApiVersion}Events{EventName}(ev1::Event{EventName} {
            slot: u64v(e.slot),
            block: root(&e.block),
            // Map other fields; use the hexfmt helpers (`prefixed`, `trimmed`, `go_sharp`)
            // so hex strings match the existing events
        }),
        extra: Some(AdditionalData::Eth{ApiVersion}Events{EventName}(
            AdditionalEth{ApiVersion}Events{EventName}Data {
                slot: Some(w.slot_v2(e.slot, true)),
                epoch: Some(w.epoch_v2(w.epoch_of_slot(e.slot))),
                propagation: Some(w.propagation(now, e.slot)),
            },
        )),
    }
}
```

Events without a slot use the wall clock instead: `voluntary_exit` calls `wallclock_now(w)` for `wallclock_slot`/`wallclock_epoch` and `w.epoch_v2(epoch)` for the payload epoch.

### 7. Add a Duplicate Cache
**File**: `rust/crates/sentry/src/cache.rs`

Add a field to `DuplicateCache` and initialise it in `DuplicateCache::new()`:
```rust
pub(crate) struct DuplicateCache {
    // ...
    pub(crate) {event_name}: Duplicates,
}

impl DuplicateCache {
    pub(crate) fn new() -> Self {
        let d = || Duplicates::new(CONSENSUS_TTL);
        Self {
            // ...
            {event_name}: d(),
        }
    }
}
```

`Duplicates` is a sharded TTL set (7 minutes, `CONSENSUS_TTL`) that sweeps expired keys as it is used, so there is nothing to start or stop. Use `seen(key)` with a `u64` key, or `seen_bytes(data)` to hash the raw payload.

### 8. Subscribe to the Topic in the Sentry
**File**: `rust/crates/sentry/src/sentry.rs`

`spawn_subscriptions` opens one SSE stream per topic in `ethereum.beaconSubscriptions` (or `DEFAULT_TOPICS` when the config leaves it unset) and logs `unsupported event topic` for anything it does not know. Topics Lighthouse cannot decode take the raw path: `run_raw` reads `/eth/v1/events?topics={event_topic}` through the `sse` decoder and passes each message to `on_raw`.

Add the topic to the raw list:
```rust
"attestation"
| "single_attestation"
// ...
| "{event_topic}" => {
    self.spawn_producer(async move { me.run_raw(topic, counter).await });
}
```

Add an arm to `on_raw`. It already returns early when the beacon node is not synced and clones the wallclock; `emit` decorates the event with the client meta (including the NTP clock drift) and sends it to every sink:
```rust
"{event_topic}" => {
    let e: events::{EventName} = serde_json::from_str(data)?;
    if c.{event_name}.seen(e.dedup_key()) {
        return Ok(());
    }
    events::{event_name}(&w, now, &e)
}
```
Use `events::versioned(data)?` instead of `serde_json::from_str` when beacon nodes wrap the payload in `{"version":..,"data":..}`, and `c.{event_name}.seen_bytes(data.as_bytes())` when the raw payload is a good duplicate key.

If Lighthouse's `EventKind` already decodes the topic, add it to the typed list (`"head" | "block" | "voluntary_exit" | ...`) instead and match it in `on_typed`, as `voluntary_exit` does:
```rust
EventKind::VoluntaryExit(e) => {
    if Self::dedupe_typed(&c.voluntary_exit, e)? {
        return Ok(());
    }
    events::voluntary_exit(&w, e)
}
```

Add the topic to `DEFAULT_TOPICS` only if every sentry should subscribe to it without a config change.

### 9. Accept the Event in the Server
**File**: `rust/crates/server/src/events.rs`

The event ingester (`rust/crates/server/src/ingest.rs`) calls `events::validate`, `events::filter` and `events::append_server_meta` for every event. `validate` rejects names missing from the `routes!` table, and that error fails the **whole** request, so a sentry sending the new event to a server without this entry loses every event in the batch.

Add the name and its `Data` variant to `routes!` (alphabetical order):
```rust
routes! {
    // ...
    "BEACON_API_ETH_{API_VERSION}_EVENTS_{EVENT_NAME}" => Eth{ApiVersion}Events{EventName},
    // ...
}
```

That checks the payload type, which is all most sentry events need. Add an arm to `validate` only for event-specific checks:
```rust
Some(Data::Eth{ApiVersion}Events{EventName}(d)) if d.field_name.is_empty() => invalid("field_name is empty"),
```
`filter` (drop duplicates server-side) and `append_server_meta` (server-side enrichment such as peer geo) only need arms when the event needs that behaviour.

### 10. Create ClickHouse Migration
**File**: `deploy/migrations/clickhouse/xatu/{NEXT_NUMBER}_{event_name}.up.sql`

> Sentry events are raw-event tables, so they live in the **`xatu`** migration set.
> The `xatu` set is **database-agnostic** — it is applied to every raw pipeline
> database (e.g. `default`, `devnets`) via the migration matrix. Therefore:
> - **Never** qualify objects with a database name (write `beacon_api_...`, not
>   `default.beacon_api_...`). Unqualified names resolve to the connection's
>   `database=` at apply time.
> - Distributed engines must target **`currentDatabase()`**, not a literal db.
> - Keep the `{database}` macro in the Replicated path so each database gets its
>   own ZooKeeper path.
> - Do **not** `CREATE DATABASE` in a migration (databases are created out-of-band).
>
> `deploy/migrations/clickhouse/lint.sh` checks these rules. Use the number after the
> highest existing migration (numbers can have gaps). `xatu migrate clickhouse` embeds
> every `*.sql` in the set at build time (`rust/crates/clickhouse/build.rs`).

Follow `002_fast_confirmation.up.sql`:
```sql
CREATE TABLE IF NOT EXISTS beacon_api_eth_{api_version}_events_{event_name}_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(3) COMMENT 'When the sentry received the event from a beacon node' CODEC(DoubleDelta, ZSTD(1)),
    `slot` UInt32 COMMENT 'Slot number in the beacon API event stream payload' CODEC(DoubleDelta, ZSTD(1)),
    `slot_start_date_time` DateTime COMMENT 'The wall clock time when the slot started' CODEC(DoubleDelta, ZSTD(1)),
    `propagation_slot_start_diff` UInt32 COMMENT 'The difference between the event_date_time and the slot_start_date_time' CODEC(ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch number in the beacon API event stream payload' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),

    -- Event-specific columns
    `field_name` String COMMENT 'Describe the field' CODEC(ZSTD(1)),
    `array_field` Array(String) COMMENT 'Describe the field' CODEC(ZSTD(1)),

    -- Standard metadata columns
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the client that generated the event',
    `meta_client_version` LowCardinality(String) COMMENT 'Version of the client that generated the event',
    `meta_client_implementation` LowCardinality(String) COMMENT 'Implementation of the client that generated the event',
    `meta_client_os` LowCardinality(String) COMMENT 'Operating system of the client that generated the event',
    `meta_client_ip` Nullable(IPv6) COMMENT 'IP address of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_city` LowCardinality(String) COMMENT 'City of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_country` LowCardinality(String) COMMENT 'Country of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_country_code` LowCardinality(String) COMMENT 'Country code of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_continent_code` LowCardinality(String) COMMENT 'Continent code of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_longitude` Nullable(Float64) COMMENT 'Longitude of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_latitude` Nullable(Float64) COMMENT 'Latitude of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_number` Nullable(UInt32) COMMENT 'Autonomous system number of the client that generated the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_organization` Nullable(String) COMMENT 'Autonomous system organization of the client that generated the event' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name',
    `meta_consensus_version` LowCardinality(String) COMMENT 'Ethereum consensus client version that generated the event',
    `meta_consensus_version_major` LowCardinality(String) COMMENT 'Ethereum consensus client major version that generated the event',
    `meta_consensus_version_minor` LowCardinality(String) COMMENT 'Ethereum consensus client minor version that generated the event',
    `meta_consensus_version_patch` LowCardinality(String) COMMENT 'Ethereum consensus client patch version that generated the event',
    `meta_consensus_implementation` LowCardinality(String) COMMENT 'Ethereum consensus client implementation that generated the event',
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1))
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(slot_start_date_time))
ORDER BY (meta_network_name, slot_start_date_time, meta_client_name)
COMMENT 'Contains beacon API eventstream "{event_topic}" data from each sentry client attached to a beacon node.';

CREATE TABLE IF NOT EXISTS beacon_api_eth_{api_version}_events_{event_name} ON CLUSTER '{cluster}'
AS beacon_api_eth_{api_version}_events_{event_name}_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'beacon_api_eth_{api_version}_events_{event_name}_local', cityHash64(slot_start_date_time, meta_network_name, meta_client_name))
COMMENT 'Contains beacon API eventstream "{event_topic}" data from each sentry client attached to a beacon node.';
```

**File**: `deploy/migrations/clickhouse/xatu/{NEXT_NUMBER}_{event_name}.down.sql`

```sql
DROP TABLE IF EXISTS beacon_api_eth_{api_version}_events_{event_name} ON CLUSTER '{cluster}';
DROP TABLE IF EXISTS beacon_api_eth_{api_version}_events_{event_name}_local ON CLUSTER '{cluster}';
```

Then run `make .proto-clickhouse` (needs Docker and buf) to regenerate the typed read package `pkg/proto/clickhouse` from the migrations; the `ClickHouse protos` CI workflow fails when it drifts.

### 11. Add the ClickHouse Route
There is no Vector Kafka-to-ClickHouse pipeline any more. The server's Kafka output writes protobuf to `xatu-protobuf-${event-name}` (`xatu-protobuf-beacon-api-eth-{api_version}-events-{event-name}`, see `deploy/local/docker-compose/xatu-server.yaml`), and consumoor (`rust/crates/consumoor`) and the `clickhouse` output sink write rows through the per-table routes in `rust/crates/clickhouse`. The router nacks an event with no route unless it is listed in `UNSUPPORTED` in `rust/crates/clickhouse/src/route/mod.rs`, so add the route before the event is shipped.

**File**: `rust/crates/clickhouse/routes.yaml`

Add the table under `tables:` (alphabetical), as `beacon_api_eth_v1_events_voluntary_exit` and `beacon_api_eth_v1_events_fast_confirmation` do:
```yaml
  beacon_api_eth_{api_version}_events_{event_name}:
    events: [BEACON_API_ETH_{API_VERSION}_EVENTS_{EVENT_NAME}]
    require:
      - payload.slot
    columns:
      some_column: additional.some.path
```
`require` lists paths whose absence makes the event invalid. Columns resolve by convention (the column name is split on `_` and matched as a field path against the event's additional data and payload; `SlotV2`/`EpochV2` give their number, timestamps become `DateTime`), so `slot`, `slot_start_date_time`, `propagation_slot_start_diff`, `epoch`, `epoch_start_date_time` and payload fields of the same name need no entry. Add a `columns:` entry only for a column that does not match. The expression language is documented at the top of `rust/crates/clickhouse/rowgen/src/main.rs`.

Generate the route against a local ClickHouse with the migrations applied (`docker compose up -d xatu-clickhouse-01 ...` then `docker compose up xatu-clickhouse-migrator`):
```bash
cd rust
cargo run -p xatu-clickhouse-rowgen -- --url http://localhost:8123 --password "$CLICKHOUSE_PASSWORD"
```
This writes `rust/crates/clickhouse/src/route/generated/beacon_api_eth_{api_version}_events_{event_name}.rs` (the columnar `Batch`, its `Flatten` impl and `route()`, compare `beacon_api_eth_v1_events_voluntary_exit.rs`) and registers it in `generated/mod.rs`. Never edit the generated files by hand; change `routes.yaml` and regenerate.

**Go `pkg/clickhouse/route`**: still built for the Go `pkg/output/clickhouse` sink, and two of its tests (`TestRegistryCoversAllKnownEvents` in `routes_test.go`, `TestCompletenessEveryEventNameHasRoute` in `completeness_test.go`) fail for any `Event_Name` without a Go route or a documented exclusion. No remaining Go component emits sentry events, so add the new name with a reason to `intentionallyUnsupportedEvents` in `pkg/clickhouse/route/unsupported_events.go` and to `eventNamesWithoutRoute` in `pkg/clickhouse/route/completeness_test.go`. Mirror the Go route instead (`make clickhouse-routes`, then a hand-written file like `pkg/clickhouse/route/beacon/beacon_api_eth_v1_events_voluntary_exit.go`) only if the Go output must write this table.

## Testing Checklist

- [ ] Sentry unit tests in the `tests` module of `rust/crates/sentry/src/events.rs`: decode a sample SSE payload, convert it and assert the `Data` fields and additional data (slot, epoch, propagation); assert equal payloads give one `dedup_key`
- [ ] Server: extend `known_names_validate_their_payload_type` in `rust/crates/server/src/events.rs` (right payload validates, wrong payload is `RouteError::Invalid`) and test any extra `validate` rule
- [ ] ClickHouse route: flatten a sample `DecoratedEvent` through `xatu_clickhouse::route::all()` and check the row count and values; a nil payload or missing `require` path must be rejected
- [ ] Go route tests pass: `go test ./pkg/clickhouse/...`
- [ ] ClickHouse migration up/down applies cleanly and `deploy/migrations/clickhouse/lint.sh` passes
- [ ] `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` in `rust/` (no `unwrap`/`expect` outside tests)
- [ ] `cargo nextest run --workspace` (or `cargo test --workspace`) in `rust/`
- [ ] End-to-end pipeline test: sentry with `{event_topic}` in `ethereum.beaconSubscriptions` → server → Kafka → consumoor → ClickHouse (`docker compose up`, then query the new table)
- [ ] Performance test with high event volume

## Common Gotchas

1. **Field Numbers**: Always use the next available field number in protobuf
2. **Event Names**: Use consistent naming: BEACON_API_ETH_{VERSION}_EVENTS_{NAME}
3. **Topic Wiring**: A topic must be in the raw or typed list in `spawn_subscriptions` *and* handled in `on_raw`/`on_typed`; otherwise the sentry logs `unsupported event topic` or `unknown event topic`
4. **Duplicate Cache**: Add the field to `DuplicateCache` in `cache.rs`; pick a dedup key that identical events from one beacon node share
5. **Server Routes**: An event name missing from `routes!` in `rust/crates/server/src/events.rs` fails the whole batch it arrives in
6. **ClickHouse Route**: Without a `routes.yaml` entry and regenerated route, consumoor nacks the event; the table name in `routes.yaml` must match the migration exactly
7. **Go Route Tests**: Every new `Event_Name` needs a Go route or an entry in both Go allowlists, or `go test ./pkg/clickhouse/...` fails
8. **ClickHouse Types**: Use appropriate ClickHouse types for your data and include `meta_client_clock_drift`
9. **Migration Numbers**: Use the number after the highest existing migration and regenerate `pkg/proto/clickhouse`
10. **Kafka Topics**: The server's topic is derived from the event name: `xatu-protobuf-beacon-api-eth-{version}-events-{name}`

## File Checklist

- [ ] `pkg/proto/eth/{api_version}/events.proto` - Event message
- [ ] `pkg/proto/xatu/event_ingester.proto` - Enum, oneof, additional data
- [ ] `rust/crates/sentry/src/events.rs` - Payload struct, dedup key and conversion function
- [ ] `rust/crates/sentry/src/cache.rs` - Duplicate cache field and initialization
- [ ] `rust/crates/sentry/src/sentry.rs` - Topic in `spawn_subscriptions` and arm in `on_raw`/`on_typed`
- [ ] `rust/crates/server/src/events.rs` - `routes!` entry (and optional validation)
- [ ] `deploy/migrations/clickhouse/xatu/{number}_{event_name}.up.sql` - Schema (database-agnostic: no db qualifiers, Distributed uses currentDatabase())
- [ ] `deploy/migrations/clickhouse/xatu/{number}_{event_name}.down.sql` - Rollback
- [ ] `pkg/proto/clickhouse/` - Regenerated with `make .proto-clickhouse`
- [ ] `rust/crates/clickhouse/routes.yaml` - Table mapping
- [ ] `rust/crates/clickhouse/src/route/generated/` - Regenerated route and `mod.rs`
- [ ] `pkg/clickhouse/route/unsupported_events.go` and `pkg/clickhouse/route/completeness_test.go` - Go allowlists (or a Go route)

## Final Steps

1. Run `buf generate` to generate the Go protobuf code (the Rust bindings regenerate on `cargo build`)
2. Build and test locally (`cargo build`, the Rust lint gate and tests in `rust/`, `go test ./pkg/...`)
3. Run database migrations and `make .proto-clickhouse`
4. Generate the ClickHouse route with `clickhouse-rowgen`
5. Deploy and monitor end-to-end data flow
