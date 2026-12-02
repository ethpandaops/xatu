-- Additive client bandwidth and Brakebear infrastructure routes.
CREATE TABLE IF NOT EXISTS otel_cl_traffic_context_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Storage ingestion time',
    `event_date_time` DateTime64(9) COMMENT 'Exact raw source event timestamp, never collector-corrected',
    `node_id` LowCardinality(String) COMMENT 'Source logical node; infra/<host> for Brakebear',
    `service_name` LowCardinality(String) COMMENT 'Source service identity',
    `process_id` String COMMENT 'Source process UUID, distinct from collector',
    `event_seq` UInt64 COMMENT 'Source logical event sequence; exact retries/conflicts retained',
    `context_id` String COMMENT 'Family-local immutable source context reference',
    `mode` LowCardinality(String) COMMENT 'production, experiment or replay',
    `schema_version` LowCardinality(String) COMMENT 'Shared wire envelope version',
    `source_resource_json` String COMMENT 'Exact original OTLP resource attributes separate from collector',
    `source_host_id` String COMMENT 'Source host.id resource, mandatory for infrastructure; empty if absent on client',
    `canonical_record_json` String COMMENT 'Validated exact canonical source record; missing reasons, UInt64 strings and nanoseconds preserved',
    `payload_hash` FixedString(64) COMMENT 'SHA256 canonical source plus source host identity for retry/conflict diagnostics',
    `network` String COMMENT 'Source declared network',
    `genesis_validators_root` String COMMENT 'Source chain identity',
    `effective_from_mono_ns` UInt64 COMMENT 'Context activation boundary',
    `window_origin_mono_ns` UInt64 COMMENT 'Fixed source process window origin',
    `anchor_unix_ns` UInt64 COMMENT 'Fixed raw source UTC anchor',
    `anchor_mono_ns` UInt64 COMMENT 'Fixed source monotonic anchor',
    `legacy_mode` LowCardinality(String) COMMENT 'disabled, mirror or not_comparable',
    `descriptor_categories` Array(String) COMMENT 'Ordered bounded category descriptors',
    `descriptor_representations` Array(String) COMMENT 'Ordered complete/partial representations',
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
COMMENT 'Immutable source observations; duplicates/conflicts and unresolved references retained for explicit reconciliation';
CREATE TABLE IF NOT EXISTS otel_cl_traffic_context ON CLUSTER '{cluster}'
AS otel_cl_traffic_context_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_traffic_context_local', cityHash64(process_id, event_seq));

CREATE TABLE IF NOT EXISTS otel_cl_traffic_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Storage ingestion time',
    `event_date_time` DateTime64(9) COMMENT 'Exact raw source event timestamp, never collector-corrected',
    `node_id` LowCardinality(String) COMMENT 'Source logical node; infra/<host> for Brakebear',
    `service_name` LowCardinality(String) COMMENT 'Source service identity',
    `process_id` String COMMENT 'Source process UUID, distinct from collector',
    `event_seq` UInt64 COMMENT 'Source logical event sequence; exact retries/conflicts retained',
    `context_id` String COMMENT 'Family-local immutable source context reference',
    `mode` LowCardinality(String) COMMENT 'production, experiment or replay',
    `schema_version` LowCardinality(String) COMMENT 'Shared wire envelope version',
    `source_resource_json` String COMMENT 'Exact original OTLP resource attributes separate from collector',
    `source_host_id` String COMMENT 'Source host.id resource, mandatory for infrastructure; empty if absent on client',
    `canonical_record_json` String COMMENT 'Validated exact canonical source record; missing reasons, UInt64 strings and nanoseconds preserved',
    `payload_hash` FixedString(64) COMMENT 'SHA256 canonical source plus source host identity for retry/conflict diagnostics',
    `window_start_unix_ns` UInt64 COMMENT 'Exact nominal source UTC start',
    `window_start_mono_ns` UInt64 COMMENT 'Exact nominal source monotonic start',
    `descriptor_ids` Array(UInt64) COMMENT 'Flattened descriptor, bucket, direction rows',
    `bucket_indices` Array(UInt64) COMMENT 'Zero-based 100ms bucket index',
    `directions` Array(String) COMMENT 'rx or tx',
    `payload_bytes` Array(Nullable(UInt64)) COMMENT 'Exact encoded payload-copy bytes; NULL is missing, not zero',
    `units` Array(Nullable(UInt64)) COMMENT 'Exact copy/partial units; NULL is missing',
    `missing_reasons` Array(String) COMMENT 'Missing marker aligned with each value; empty when observed',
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
COMMENT 'Immutable source observations; duplicates/conflicts and unresolved references retained for explicit reconciliation';
CREATE TABLE IF NOT EXISTS otel_cl_traffic ON CLUSTER '{cluster}'
AS otel_cl_traffic_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_traffic_local', cityHash64(process_id, event_seq));

CREATE TABLE IF NOT EXISTS otel_infra_network_context_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Storage ingestion time',
    `event_date_time` DateTime64(9) COMMENT 'Exact raw source event timestamp, never collector-corrected',
    `node_id` LowCardinality(String) COMMENT 'Source logical node; infra/<host> for Brakebear',
    `service_name` LowCardinality(String) COMMENT 'Source service identity',
    `process_id` String COMMENT 'Source process UUID, distinct from collector',
    `event_seq` UInt64 COMMENT 'Source logical event sequence; exact retries/conflicts retained',
    `context_id` String COMMENT 'Family-local immutable source context reference',
    `mode` LowCardinality(String) COMMENT 'production, experiment or replay',
    `schema_version` LowCardinality(String) COMMENT 'Shared wire envelope version',
    `source_resource_json` String COMMENT 'Exact original OTLP resource attributes separate from collector',
    `source_host_id` String COMMENT 'Source host.id resource, mandatory for infrastructure; empty if absent on client',
    `canonical_record_json` String COMMENT 'Validated exact canonical source record; missing reasons, UInt64 strings and nanoseconds preserved',
    `payload_hash` FixedString(64) COMMENT 'SHA256 canonical source plus source host identity for retry/conflict diagnostics',
    `network` String COMMENT 'Source deployment network',
    `contract_version` String COMMENT 'Infrastructure contract version',
    `host_boot_id` String COMMENT 'Observed host boot identity',
    `observed_mono_ns` UInt64 COMMENT 'Source context discovery monotonic time',
    `source_ids` Array(String) COMMENT 'Selected kernel boundary sources',
    `source_generations` Array(String) COMMENT 'Counter continuity generation per source',
    `service_node_ids` Array(String) COMMENT 'Actual associated client logical nodes; never collector process IDs',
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
COMMENT 'Immutable source observations; duplicates/conflicts and unresolved references retained for explicit reconciliation';
CREATE TABLE IF NOT EXISTS otel_infra_network_context ON CLUSTER '{cluster}'
AS otel_infra_network_context_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_infra_network_context_local', cityHash64(process_id, event_seq));

CREATE TABLE IF NOT EXISTS otel_infra_network_samples_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Storage ingestion time',
    `event_date_time` DateTime64(9) COMMENT 'Exact raw source event timestamp, never collector-corrected',
    `node_id` LowCardinality(String) COMMENT 'Source logical node; infra/<host> for Brakebear',
    `service_name` LowCardinality(String) COMMENT 'Source service identity',
    `process_id` String COMMENT 'Source process UUID, distinct from collector',
    `event_seq` UInt64 COMMENT 'Source logical event sequence; exact retries/conflicts retained',
    `context_id` String COMMENT 'Family-local immutable source context reference',
    `mode` LowCardinality(String) COMMENT 'production, experiment or replay',
    `schema_version` LowCardinality(String) COMMENT 'Shared wire envelope version',
    `source_resource_json` String COMMENT 'Exact original OTLP resource attributes separate from collector',
    `source_host_id` String COMMENT 'Source host.id resource, mandatory for infrastructure; empty if absent on client',
    `canonical_record_json` String COMMENT 'Validated exact canonical source record; missing reasons, UInt64 strings and nanoseconds preserved',
    `payload_hash` FixedString(64) COMMENT 'SHA256 canonical source plus source host identity for retry/conflict diagnostics',
    `contract_version` String COMMENT 'Infrastructure contract version',
    `window_seq` UInt64 COMMENT 'Nominal one-second monotonic window sequence',
    `fragment_index` UInt64 COMMENT 'Zero-based fragment index',
    `fragment_count` UInt64 COMMENT 'Required fragments for this context/window',
    `start_anchor_unix_ns` UInt64 COMMENT 'Actual raw UTC start anchor',
    `start_anchor_mono_ns` UInt64 COMMENT 'Actual monotonic start anchor',
    `anchor_unix_ns` UInt64 COMMENT 'Actual raw UTC final anchor',
    `anchor_mono_ns` UInt64 COMMENT 'Actual monotonic final anchor',
    `clock_continuity` LowCardinality(String) COMMENT 'within_tolerance, discontinuity or unknown',
    `read_source_ids` Array(String) COMMENT 'One entry per actual read',
    `read_poll_seqs` Array(UInt64) COMMENT 'Source poll identity',
    `read_start_mono_ns` Array(UInt64) COMMENT 'Actual read start, not nominal tick',
    `read_end_mono_ns` Array(UInt64) COMMENT 'Actual read completion/deadline',
    `read_statuses` Array(String) COMMENT 'Actual per-source read status',
    `value_read_indices` Array(UInt64) COMMENT 'Read index for each flattened metric value',
    `value_metric_indices` Array(UInt64) COMMENT 'Descriptor-aligned index for each metric value',
    `metric_values` Array(Nullable(UInt64)) COMMENT 'Exact cumulative counters/gauges; NULL is explicit missing',
    `missing_reasons` Array(String) COMMENT 'Aligned missing reason; empty when numeric',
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
COMMENT 'Immutable source observations; duplicates/conflicts and unresolved references retained for explicit reconciliation';
CREATE TABLE IF NOT EXISTS otel_infra_network_samples ON CLUSTER '{cluster}'
AS otel_infra_network_samples_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_infra_network_samples_local', cityHash64(process_id, event_seq));
