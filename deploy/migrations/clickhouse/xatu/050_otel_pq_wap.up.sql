ALTER TABLE otel_pq_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_requests_coverage` Nullable(String) COMMENT 'Selected tracker request observations: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_description` Nullable(String) COMMENT 'Selected tracker request observations: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_request_writes_coverage` Nullable(String) COMMENT 'Successful local request frame flushes: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_request_writes_description` Nullable(String) COMMENT 'Successful local request frame flushes: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_coverage` Nullable(String) COMMENT 'Verified signer coverage visible to publication suppression: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_description` Nullable(String) COMMENT 'Verified signer coverage visible to publication suppression: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_coverage` Nullable(String) COMMENT 'Decisive committee duty suppression checks: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_description` Nullable(String) COMMENT 'Decisive committee duty suppression checks: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_service_coverage` Nullable(String) COMMENT 'Sampled provider request service: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_service_description` Nullable(String) COMMENT 'Sampled provider request service: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1));

ALTER TABLE otel_pq_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_requests_coverage` Nullable(String) COMMENT 'Selected tracker request observations: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_description` Nullable(String) COMMENT 'Selected tracker request observations: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_request_writes_coverage` Nullable(String) COMMENT 'Successful local request frame flushes: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_request_writes_description` Nullable(String) COMMENT 'Successful local request frame flushes: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_coverage` Nullable(String) COMMENT 'Verified signer coverage visible to publication suppression: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_description` Nullable(String) COMMENT 'Verified signer coverage visible to publication suppression: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_coverage` Nullable(String) COMMENT 'Decisive committee duty suppression checks: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_description` Nullable(String) COMMENT 'Decisive committee duty suppression checks: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_service_coverage` Nullable(String) COMMENT 'Sampled provider request service: observed, not_exposed, not_applicable or disabled, NULL when WAP is undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_service_description` Nullable(String) COMMENT 'Sampled provider request service: hook, sampling, gaps and any correlation scheme' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_received_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_requests_started_date_time` Nullable(DateTime64(9)) COMMENT 'Tracker creation, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_mono_ns` Nullable(UInt64) COMMENT 'Tracker creation, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_process_id` Nullable(String) COMMENT 'Tracker creation, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_sample` Nullable(String) COMMENT 'Ordinary, duty or both sampling cohort, NULL when attachment omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us` Array(UInt32) COMMENT 'First accepted advertisement, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_request_us` Array(UInt32) COMMENT 'First local admitted request, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us` Array(UInt32) COMMENT 'First successful local flush of a complete request frame, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request` Array(UInt16) COMMENT 'Eligible distinct providers immediately before first admission, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries` Array(UInt16) COMMENT 'Subsequent admissions, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts` Array(UInt16) COMMENT 'Admitted attempts whose deadline was observed to expire, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_tags` Array(String) COMMENT 'Optional opaque experiment request tags in native piece order, empty element means untagged' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_received ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_requests_started_date_time` Nullable(DateTime64(9)) COMMENT 'Tracker creation, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_mono_ns` Nullable(UInt64) COMMENT 'Tracker creation, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_process_id` Nullable(String) COMMENT 'Tracker creation, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_sample` Nullable(String) COMMENT 'Ordinary, duty or both sampling cohort, NULL when attachment omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us` Array(UInt32) COMMENT 'First accepted advertisement, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_request_us` Array(UInt32) COMMENT 'First local admitted request, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us` Array(UInt32) COMMENT 'First successful local flush of a complete request frame, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request` Array(UInt16) COMMENT 'Eligible distinct providers immediately before first admission, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries` Array(UInt16) COMMENT 'Subsequent admissions, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts` Array(UInt16) COMMENT 'Admitted attempts whose deadline was observed to expire, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_tags` Array(String) COMMENT 'Optional opaque experiment request tags in native piece order, empty element means untagged' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_receive_incomplete_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_requests_started_date_time` Nullable(DateTime64(9)) COMMENT 'Tracker creation, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_mono_ns` Nullable(UInt64) COMMENT 'Tracker creation, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_process_id` Nullable(String) COMMENT 'Tracker creation, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_sample` Nullable(String) COMMENT 'Ordinary, duty or both sampling cohort, NULL when attachment omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us` Array(UInt32) COMMENT 'First accepted advertisement, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_request_us` Array(UInt32) COMMENT 'First local admitted request, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us` Array(UInt32) COMMENT 'First successful local flush of a complete request frame, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request` Array(UInt16) COMMENT 'Eligible distinct providers immediately before first admission, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries` Array(UInt16) COMMENT 'Subsequent admissions, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts` Array(UInt16) COMMENT 'Admitted attempts whose deadline was observed to expire, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_tags` Array(String) COMMENT 'Optional opaque experiment request tags in native piece order, empty element means untagged' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_receive_incomplete ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_requests_started_date_time` Nullable(DateTime64(9)) COMMENT 'Tracker creation, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_mono_ns` Nullable(UInt64) COMMENT 'Tracker creation, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_started_process_id` Nullable(String) COMMENT 'Tracker creation, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_sample` Nullable(String) COMMENT 'Ordinary, duty or both sampling cohort, NULL when attachment omitted' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us` Array(UInt32) COMMENT 'First accepted advertisement, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_available_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_request_us` Array(UInt32) COMMENT 'First local admitted request, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us` Array(UInt32) COMMENT 'First successful local flush of a complete request frame, indexed by native piece, microseconds from tracker creation, UInt32 max means unreached, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_us_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request` Array(UInt16) COMMENT 'Eligible distinct providers immediately before first admission, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_providers_at_request_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries` Array(UInt16) COMMENT 'Subsequent admissions, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_retries_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts` Array(UInt16) COMMENT 'Admitted attempts whose deadline was observed to expire, indexed by native piece, empty when absent or unavailable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_timeouts_missing` Nullable(String) COMMENT 'Explicit not_exposed marker for the whole vector, NULL otherwise' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_requests_first_write_tags` Array(String) COMMENT 'Optional opaque experiment request tags in native piece order, empty element means untagged' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_processed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_date_time` Nullable(DateTime64(9)) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_mono_ns` Nullable(UInt64) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_process_id` Nullable(String) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_missing` Nullable(String) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, not_reached, not_exposed or not_applicable when supplied' CODEC(ZSTD(1));

ALTER TABLE otel_pq_aggregate_processed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_date_time` Nullable(DateTime64(9)) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_mono_ns` Nullable(UInt64) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_process_id` Nullable(String) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_ready_missing` Nullable(String) COMMENT 'First verified signer coverage visible to the local suppression check for this attempt, not_reached, not_exposed or not_applicable when supplied' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_completed_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_suppression_checked_date_time` Nullable(DateTime64(9)) COMMENT 'Decisive committee duty suppression check, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_checked_mono_ns` Nullable(UInt64) COMMENT 'Decisive committee duty suppression check, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_checked_process_id` Nullable(String) COMMENT 'Decisive committee duty suppression check, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_decision` Nullable(String) COMMENT 'Final suppression decision: suppress or proceed, NULL when absent' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_topic` Nullable(String) COMMENT 'Full gossip topic of the native WOOF aggregate' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_transport` Nullable(String) COMMENT 'Native aggregate transport, waggle' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1));

ALTER TABLE otel_pq_duty_completed ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `wap_suppression_checked_date_time` Nullable(DateTime64(9)) COMMENT 'Decisive committee duty suppression check, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_checked_mono_ns` Nullable(UInt64) COMMENT 'Decisive committee duty suppression check, source monotonic nanoseconds' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_checked_process_id` Nullable(String) COMMENT 'Decisive committee duty suppression check, source clock process ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_decision` Nullable(String) COMMENT 'Final suppression decision: suppress or proceed, NULL when absent' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_topic` Nullable(String) COMMENT 'Full gossip topic of the native WOOF aggregate' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_transport` Nullable(String) COMMENT 'Native aggregate transport, waggle' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_slot` Nullable(UInt64) COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_aggregator_index` Nullable(UInt64) COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `wap_suppression_covering_message_woof_header_root` Nullable(FixedString(66)) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1));

CREATE TABLE IF NOT EXISTS otel_pq_wap_service_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_pq_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `message_topic` LowCardinality(String) COMMENT 'Full gossip topic of the native WOOF aggregate',
    `message_transport` LowCardinality(String) COMMENT 'Native aggregate transport, waggle',
    `message_slot` UInt64 COMMENT 'Slot in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    `message_aggregator_index` UInt64 COMMENT 'Aggregator index in the native WOOF aggregate ID' CODEC(ZSTD(1)),
    `message_woof_header_root` FixedString(66) COMMENT 'SSZ tree root of the unsigned WOOF AggregateHeader' CODEC(ZSTD(1)),
    `request_received_date_time` DateTime64(9) COMMENT 'Decoded provider request bitmap, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `request_received_mono_ns` UInt64 COMMENT 'Decoded provider request bitmap, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `request_received_process_id` LowCardinality(String) COMMENT 'Decoded provider request bitmap, source clock process ID',
    `requested_indices` Array(UInt8) COMMENT 'Distinct requested native piece indices in ascending order' CODEC(ZSTD(1)),
    `response_offsets_us` Array(UInt32) COMMENT 'First local response flush per requested index, microseconds from decode, UInt32 max means unreached' CODEC(ZSTD(1)),
    `request_tag` Nullable(String) COMMENT 'Optional opaque experiment-scoped 128-bit request correlation tag' CODEC(ZSTD(1)),
    `terminal_date_time` DateTime64(9) COMMENT 'Provider observation closure, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `terminal_mono_ns` UInt64 COMMENT 'Provider observation closure, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `terminal_process_id` LowCardinality(String) COMMENT 'Provider observation closure, source clock process ID',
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
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the collector reported, NULL when unavailable' CODEC(ZSTD(1)),
    `record_digest` String COMMENT 'Digest of the wire 0.6 source record to retain conflicting payloads' CODEC(ZSTD(1))
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(event_date_time))
PRIMARY KEY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq, record_digest)
COMMENT 'Each row is one pq.wap_service event for a sampled decoded, nonempty Waggle request bitmap at provider closure.';

CREATE TABLE IF NOT EXISTS otel_pq_wap_service ON CLUSTER '{cluster}'
AS otel_pq_wap_service_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_pq_wap_service_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is one pq.wap_service event for a sampled decoded, nonempty Waggle request bitmap at provider closure.';
