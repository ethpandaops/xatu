-- Additive native CL readiness results; independent of pending legacy timestamp/size migrations.
CREATE TABLE IF NOT EXISTS otel_cl_object_stage_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_cl_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.3',
    `canonical_record_json` String COMMENT 'Lossless canonical CL record; decimal nanoseconds and uint64 strings retain exact source values',
    `payload_hash` FixedString(64) COMMENT 'SHA256 of canonical record for exact retry/conflict diagnostics; never a payload or consensus hash',
    `object_kind` LowCardinality(String) COMMENT 'beacon_block or execution_payload_envelope; empty for context',
    `slot` Nullable(UInt64) COMMENT 'Decoded object slot; NULL until decoded',
    `builder_index` Nullable(UInt64) COMMENT 'Decoded builder index including UINT64_MAX self-build sentinel; NULL for blocks/undecoded',
    `proposer_index` Nullable(UInt64) COMMENT 'Decoded block proposer index',
    `beacon_block_root` Nullable(String) COMMENT 'Unsigned beacon message root or envelope-associated beacon root',
    `signed_envelope_root` Nullable(String) COMMENT 'Signed envelope root if exposed; see canonical record missing reason',
    `execution_block_hash` Nullable(String) COMMENT 'Execution block hash if exposed',
    `message_topic` Nullable(String) COMMENT 'Full networking topic; NULL if unavailable',
    `message_gossip_id` Nullable(String) COMMENT 'Full canonical gossip ID; NULL if unavailable',
    `message_missing` LowCardinality(String) COMMENT 'Explicit not_exposed/not_applicable marker; empty when identity known',
    `outcome` LowCardinality(String) COMMENT 'Recorded attempt disposition, never inferred from absence',
    `reason` LowCardinality(String) COMMENT 'Bounded disposition reason',
    `stage_id` String COMMENT 'Native stage result ID; qualify with source process_id',
    `stage` LowCardinality(String) COMMENT 'import, data_availability or execution; raw logical newPayload outcome is retained',
    `related_receipt_id` Nullable(String) COMMENT 'Actual carried local receipt reference; NULL is not a fabricated association',
    `related_receipt_missing` LowCardinality(String) COMMENT 'Missing reference reason; empty when known',
    `related_attempt_id` Nullable(String) COMMENT 'Actual carried local processing attempt reference',
    `related_attempt_missing` LowCardinality(String) COMMENT 'Missing reference reason; empty when known',
    `observed_date_time` DateTime64(9) COMMENT 'Exact native result UTC; may follow closed processing summary by more than two slots',
    `observed_mono_ns` UInt64 COMMENT 'Exact source process monotonic native result time; zero is measured',
    `meta_client_name` LowCardinality(String) COMMENT 'Name of the sentry that received the event',
    `meta_client_version` LowCardinality(String) COMMENT 'Version of the sentry that received the event',
    `meta_client_implementation` LowCardinality(String) COMMENT 'Implementation of the sentry that received the event',
    `meta_client_os` LowCardinality(String) COMMENT 'Operating system of the sentry that received the event',
    `meta_client_ip` Nullable(IPv6) COMMENT 'IP address of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_city` LowCardinality(String) COMMENT 'City of the sentry that received the event',
    `meta_client_geo_country` LowCardinality(String) COMMENT 'Country of the sentry that received the event',
    `meta_client_geo_country_code` LowCardinality(String) COMMENT 'Country code of the sentry that received the event',
    `meta_client_geo_continent_code` LowCardinality(String) COMMENT 'Continent code of the sentry that received the event',
    `meta_client_geo_longitude` Nullable(Float64) COMMENT 'Longitude of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_latitude` Nullable(Float64) COMMENT 'Latitude of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_number` Nullable(UInt32) COMMENT 'Autonomous system number of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_client_geo_autonomous_system_organization` Nullable(String) COMMENT 'Autonomous system organization of the sentry that received the event' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name of the beacon node the sentry is attached to',
    `meta_consensus_version` LowCardinality(String) COMMENT 'Version of the consensus client the sentry is attached to',
    `meta_consensus_version_major` LowCardinality(String) COMMENT 'Major version of the consensus client the sentry is attached to',
    `meta_consensus_version_minor` LowCardinality(String) COMMENT 'Minor version of the consensus client the sentry is attached to',
    `meta_consensus_version_patch` LowCardinality(String) COMMENT 'Patch version of the consensus client the sentry is attached to',
    `meta_consensus_implementation` LowCardinality(String) COMMENT 'Implementation of the consensus client the sentry is attached to'
)
ENGINE = ReplicatedMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}')
PARTITION BY (meta_network_name, toYYYYMM(event_date_time))
ORDER BY (meta_network_name, event_date_time, process_id, event_seq, payload_hash)
COMMENT 'Immutable CL object_stage observations; retains exact retries and conflicts for explicit reconciliation';

CREATE TABLE IF NOT EXISTS otel_cl_object_stage ON CLUSTER '{cluster}'
AS otel_cl_object_stage_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_object_stage_local', cityHash64(process_id, event_seq));
