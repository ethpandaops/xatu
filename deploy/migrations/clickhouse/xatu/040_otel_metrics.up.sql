-- OTLP metric data points received by sentries, one table per metric type and a row per data point. A data point is
-- identified across export retries by its process, metric, scope, attributes and window.

CREATE TABLE IF NOT EXISTS otel_metrics_sum_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'End of the data point window (OTLP TimeUnixNano) set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `start_date_time` DateTime64(9) COMMENT 'Start of the data point window (OTLP StartTimeUnixNano), nanosecond precision, 1970-01-01 when the point has none' CODEC(ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), empty when absent',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'Instance of the emitting service (resource attribute service.instance.id), the same process UUID as its OTLP log records',
    `scope_name` LowCardinality(String) COMMENT 'Instrumentation scope name of the metric',
    `metric_name` LowCardinality(String) COMMENT 'Metric name, for example eth.cl.gossip.io',
    `metric_unit` LowCardinality(String) COMMENT 'Metric unit in UCUM, for example By',
    `attributes` Map(LowCardinality(String), String) COMMENT 'Data point attributes, non-string values as their decimal or boolean string' CODEC(ZSTD(1)),
    `value` Float64 COMMENT 'Data point value. Integer points are stored exactly, the sentry rejects integers beyond 2^53' CODEC(ZSTD(1)),
    `aggregation_temporality` LowCardinality(String) COMMENT 'Aggregation temporality: delta (the value covers start_date_time to event_date_time) or cumulative (since start_date_time)',
    `is_monotonic` Bool COMMENT 'Whether the sum only increases',
    `flags` UInt32 COMMENT 'OTLP data point flags, 1 when the point has no recorded value' CODEC(ZSTD(1)),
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
    `meta_consensus_implementation` LowCardinality(String) COMMENT 'Implementation of the consensus client the sentry is attached to',
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1))
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(event_date_time))
ORDER BY (meta_network_name, metric_name, event_date_time, node_id, service_name, process_id, scope_name, attributes, start_date_time)
COMMENT 'Each row is one data point of an allowlisted OTLP Sum metric received by a sentry over OTLP metrics.';

CREATE TABLE IF NOT EXISTS otel_metrics_sum ON CLUSTER '{cluster}'
AS otel_metrics_sum_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_metrics_sum_local', cityHash64(process_id, metric_name))
COMMENT 'Each row is one data point of an allowlisted OTLP Sum metric received by a sentry over OTLP metrics.';

CREATE TABLE IF NOT EXISTS otel_metrics_gauge_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'End of the data point window (OTLP TimeUnixNano) set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `start_date_time` DateTime64(9) COMMENT 'Start of the data point window (OTLP StartTimeUnixNano), nanosecond precision, 1970-01-01 when the point has none' CODEC(ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), empty when absent',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'Instance of the emitting service (resource attribute service.instance.id), the same process UUID as its OTLP log records',
    `scope_name` LowCardinality(String) COMMENT 'Instrumentation scope name of the metric',
    `metric_name` LowCardinality(String) COMMENT 'Metric name, for example eth.cl.gossip.io',
    `metric_unit` LowCardinality(String) COMMENT 'Metric unit in UCUM, for example By',
    `attributes` Map(LowCardinality(String), String) COMMENT 'Data point attributes, non-string values as their decimal or boolean string' CODEC(ZSTD(1)),
    `value` Float64 COMMENT 'Data point value. Integer points are stored exactly, the sentry rejects integers beyond 2^53' CODEC(ZSTD(1)),
    `flags` UInt32 COMMENT 'OTLP data point flags, 1 when the point has no recorded value' CODEC(ZSTD(1)),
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
    `meta_consensus_implementation` LowCardinality(String) COMMENT 'Implementation of the consensus client the sentry is attached to',
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1))
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(event_date_time))
ORDER BY (meta_network_name, metric_name, event_date_time, node_id, service_name, process_id, scope_name, attributes, start_date_time)
COMMENT 'Each row is one data point of an allowlisted OTLP Gauge metric received by a sentry over OTLP metrics.';

CREATE TABLE IF NOT EXISTS otel_metrics_gauge ON CLUSTER '{cluster}'
AS otel_metrics_gauge_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_metrics_gauge_local', cityHash64(process_id, metric_name))
COMMENT 'Each row is one data point of an allowlisted OTLP Gauge metric received by a sentry over OTLP metrics.';

CREATE TABLE IF NOT EXISTS otel_metrics_histogram_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'End of the data point window (OTLP TimeUnixNano) set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `start_date_time` DateTime64(9) COMMENT 'Start of the data point window (OTLP StartTimeUnixNano), nanosecond precision, 1970-01-01 when the point has none' CODEC(ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), empty when absent',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'Instance of the emitting service (resource attribute service.instance.id), the same process UUID as its OTLP log records',
    `scope_name` LowCardinality(String) COMMENT 'Instrumentation scope name of the metric',
    `metric_name` LowCardinality(String) COMMENT 'Metric name, for example eth.cl.gossip.io',
    `metric_unit` LowCardinality(String) COMMENT 'Metric unit in UCUM, for example By',
    `attributes` Map(LowCardinality(String), String) COMMENT 'Data point attributes, non-string values as their decimal or boolean string' CODEC(ZSTD(1)),
    `count` UInt64 COMMENT 'Number of recorded values' CODEC(ZSTD(1)),
    `sum` Nullable(Float64) COMMENT 'Sum of recorded values, NULL when the point has none' CODEC(ZSTD(1)),
    `min` Nullable(Float64) COMMENT 'Minimum recorded value, NULL when the point has none' CODEC(ZSTD(1)),
    `max` Nullable(Float64) COMMENT 'Maximum recorded value, NULL when the point has none' CODEC(ZSTD(1)),
    `bucket_counts` Array(UInt64) COMMENT 'Count of each bucket, one more than explicit_bounds' CODEC(ZSTD(1)),
    `explicit_bounds` Array(Float64) COMMENT 'Upper bounds of the buckets' CODEC(ZSTD(1)),
    `aggregation_temporality` LowCardinality(String) COMMENT 'Aggregation temporality: delta (the value covers start_date_time to event_date_time) or cumulative (since start_date_time)',
    `flags` UInt32 COMMENT 'OTLP data point flags, 1 when the point has no recorded value' CODEC(ZSTD(1)),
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
    `meta_consensus_implementation` LowCardinality(String) COMMENT 'Implementation of the consensus client the sentry is attached to',
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1))
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(event_date_time))
ORDER BY (meta_network_name, metric_name, event_date_time, node_id, service_name, process_id, scope_name, attributes, start_date_time)
COMMENT 'Each row is one data point of an allowlisted OTLP explicit-bucket Histogram metric received by a sentry over OTLP metrics.';

CREATE TABLE IF NOT EXISTS otel_metrics_histogram ON CLUSTER '{cluster}'
AS otel_metrics_histogram_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_metrics_histogram_local', cityHash64(process_id, metric_name))
COMMENT 'Each row is one data point of an allowlisted OTLP explicit-bucket Histogram metric received by a sentry over OTLP metrics.';
