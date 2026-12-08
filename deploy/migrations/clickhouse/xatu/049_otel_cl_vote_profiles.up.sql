ALTER TABLE otel_cl_context_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `vote_kind` LowCardinality(String) COMMENT 'Vote kind covered by this context, empty for block and envelope contexts',
    ADD COLUMN IF NOT EXISTS `vote_receipt_identity` LowCardinality(String) COMMENT 'Vote receipt key selected by the producer, gossip_id, signed_vote_root or not_exposed',
    ADD COLUMN IF NOT EXISTS `vote_receive_sources` Array(LowCardinality(String)) COMMENT 'Network sources covered by the vote receipt hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_publication_roles` Array(LowCardinality(String)) COMMENT 'Vote publication roles covered by the source' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_receipt_after_decompression` LowCardinality(String) COMMENT 'Whether the vote receipt follows decompression',
    ADD COLUMN IF NOT EXISTS `vote_receipt_after_deduplication` LowCardinality(String) COMMENT 'Whether the vote receipt follows deduplication',
    ADD COLUMN IF NOT EXISTS `vote_receipt_after_validation_queue` LowCardinality(String) COMMENT 'Whether the vote receipt follows the validation queue',
    ADD COLUMN IF NOT EXISTS `vote_handoff_status` LowCardinality(String) COMMENT 'Coverage status of the vote handoff hook',
    ADD COLUMN IF NOT EXISTS `vote_handoff_description` String COMMENT 'Source boundary of the vote handoff hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_network_result_status` LowCardinality(String) COMMENT 'Coverage status of the vote network result hook',
    ADD COLUMN IF NOT EXISTS `vote_network_result_description` String COMMENT 'Source boundary of the vote network result hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_receipt_status` LowCardinality(String) COMMENT 'Coverage status of the vote receipt hook',
    ADD COLUMN IF NOT EXISTS `vote_receipt_description` String COMMENT 'Source boundary of the vote receipt hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_decode_status` LowCardinality(String) COMMENT 'Coverage status of the vote decode hook',
    ADD COLUMN IF NOT EXISTS `vote_decode_description` String COMMENT 'Source boundary of the vote decode hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_validation_status` LowCardinality(String) COMMENT 'Coverage status of the vote validation hook',
    ADD COLUMN IF NOT EXISTS `vote_validation_description` String COMMENT 'Source boundary of the vote validation hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_import_status` LowCardinality(String) COMMENT 'Coverage status of the vote import hook',
    ADD COLUMN IF NOT EXISTS `vote_import_description` String COMMENT 'Source boundary of the vote import hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_payload_available_status` LowCardinality(String) COMMENT 'Coverage status of the vote payload available hook',
    ADD COLUMN IF NOT EXISTS `vote_payload_available_description` String COMMENT 'Source boundary of the vote payload available hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_execution_validation_status` LowCardinality(String) COMMENT 'Coverage status of the vote execution validation hook',
    ADD COLUMN IF NOT EXISTS `vote_execution_validation_description` String COMMENT 'Source boundary of the vote execution validation hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `ptc_sampling_slots_per_epoch` Nullable(UInt32) COMMENT 'Epoch length of the explicit PTC policy, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `ptc_sampling_slot_positions` Array(UInt32) COMMENT 'Sorted zero-based positions of the explicit PTC policy, empty when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_sampling_slots_per_epoch` Nullable(UInt32) COMMENT 'Epoch length of the explicit attestation policy, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_sampling_slot_positions` Array(UInt32) COMMENT 'Sorted zero-based positions of the explicit attestation policy, empty when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_rotating_sampling_slots_per_epoch` Nullable(UInt32) COMMENT 'Epoch length of the legacy rotating attestation policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_rotating_sampling_slots_sampled` Nullable(UInt32) COMMENT 'Samples per epoch of the legacy rotating attestation policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_rotating_sampling_seed` Nullable(FixedString(66)) COMMENT 'Seed of the legacy rotating attestation policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_subscriptions_status` LowCardinality(String) COMMENT 'Coverage status of effective attestation subnet subscription history',
    ADD COLUMN IF NOT EXISTS `attestation_subscriptions_description` String COMMENT 'Source boundary of effective attestation subnet subscription history' CODEC(ZSTD(1));

ALTER TABLE otel_cl_context ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `vote_kind` LowCardinality(String) COMMENT 'Vote kind covered by this context, empty for block and envelope contexts',
    ADD COLUMN IF NOT EXISTS `vote_receipt_identity` LowCardinality(String) COMMENT 'Vote receipt key selected by the producer, gossip_id, signed_vote_root or not_exposed',
    ADD COLUMN IF NOT EXISTS `vote_receive_sources` Array(LowCardinality(String)) COMMENT 'Network sources covered by the vote receipt hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_publication_roles` Array(LowCardinality(String)) COMMENT 'Vote publication roles covered by the source' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_receipt_after_decompression` LowCardinality(String) COMMENT 'Whether the vote receipt follows decompression',
    ADD COLUMN IF NOT EXISTS `vote_receipt_after_deduplication` LowCardinality(String) COMMENT 'Whether the vote receipt follows deduplication',
    ADD COLUMN IF NOT EXISTS `vote_receipt_after_validation_queue` LowCardinality(String) COMMENT 'Whether the vote receipt follows the validation queue',
    ADD COLUMN IF NOT EXISTS `vote_handoff_status` LowCardinality(String) COMMENT 'Coverage status of the vote handoff hook',
    ADD COLUMN IF NOT EXISTS `vote_handoff_description` String COMMENT 'Source boundary of the vote handoff hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_network_result_status` LowCardinality(String) COMMENT 'Coverage status of the vote network result hook',
    ADD COLUMN IF NOT EXISTS `vote_network_result_description` String COMMENT 'Source boundary of the vote network result hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_receipt_status` LowCardinality(String) COMMENT 'Coverage status of the vote receipt hook',
    ADD COLUMN IF NOT EXISTS `vote_receipt_description` String COMMENT 'Source boundary of the vote receipt hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_decode_status` LowCardinality(String) COMMENT 'Coverage status of the vote decode hook',
    ADD COLUMN IF NOT EXISTS `vote_decode_description` String COMMENT 'Source boundary of the vote decode hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_validation_status` LowCardinality(String) COMMENT 'Coverage status of the vote validation hook',
    ADD COLUMN IF NOT EXISTS `vote_validation_description` String COMMENT 'Source boundary of the vote validation hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_import_status` LowCardinality(String) COMMENT 'Coverage status of the vote import hook',
    ADD COLUMN IF NOT EXISTS `vote_import_description` String COMMENT 'Source boundary of the vote import hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_payload_available_status` LowCardinality(String) COMMENT 'Coverage status of the vote payload available hook',
    ADD COLUMN IF NOT EXISTS `vote_payload_available_description` String COMMENT 'Source boundary of the vote payload available hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `vote_execution_validation_status` LowCardinality(String) COMMENT 'Coverage status of the vote execution validation hook',
    ADD COLUMN IF NOT EXISTS `vote_execution_validation_description` String COMMENT 'Source boundary of the vote execution validation hook' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `ptc_sampling_slots_per_epoch` Nullable(UInt32) COMMENT 'Epoch length of the explicit PTC policy, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `ptc_sampling_slot_positions` Array(UInt32) COMMENT 'Sorted zero-based positions of the explicit PTC policy, empty when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_sampling_slots_per_epoch` Nullable(UInt32) COMMENT 'Epoch length of the explicit attestation policy, NULL when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_sampling_slot_positions` Array(UInt32) COMMENT 'Sorted zero-based positions of the explicit attestation policy, empty when undeclared' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_rotating_sampling_slots_per_epoch` Nullable(UInt32) COMMENT 'Epoch length of the legacy rotating attestation policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_rotating_sampling_slots_sampled` Nullable(UInt32) COMMENT 'Samples per epoch of the legacy rotating attestation policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_rotating_sampling_seed` Nullable(FixedString(66)) COMMENT 'Seed of the legacy rotating attestation policy' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_subscriptions_status` LowCardinality(String) COMMENT 'Coverage status of effective attestation subnet subscription history',
    ADD COLUMN IF NOT EXISTS `attestation_subscriptions_description` String COMMENT 'Source boundary of effective attestation subnet subscription history' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `object_fork_digest` Nullable(FixedString(10)) COMMENT 'Fork digest of the vote encoding, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_signed_vote_root` Nullable(FixedString(66)) COMMENT 'Root of the complete fork-native signed vote, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_validator_index` Nullable(UInt64) COMMENT 'Validator index of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_payload_present` Nullable(Bool) COMMENT 'Payload present flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_blob_data_available` Nullable(Bool) COMMENT 'Blob data available flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_committee_index` Nullable(UInt64) COMMENT 'Outer committee index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_attester_index` Nullable(UInt64) COMMENT 'Outer attester index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_subnet` Nullable(UInt32) COMMENT 'Observed native subnet of the single attestation, NULL when unavailable or inapplicable' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `object_fork_digest` Nullable(FixedString(10)) COMMENT 'Fork digest of the vote encoding, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_signed_vote_root` Nullable(FixedString(66)) COMMENT 'Root of the complete fork-native signed vote, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_validator_index` Nullable(UInt64) COMMENT 'Validator index of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_payload_present` Nullable(Bool) COMMENT 'Payload present flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_blob_data_available` Nullable(Bool) COMMENT 'Blob data available flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_committee_index` Nullable(UInt64) COMMENT 'Outer committee index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_attester_index` Nullable(UInt64) COMMENT 'Outer attester index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_subnet` Nullable(UInt32) COMMENT 'Observed native subnet of the single attestation, NULL when unavailable or inapplicable' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block, execution_payload_envelope, payload_attestation_message or single_attestation';

ALTER TABLE otel_cl_object_publication_local ON CLUSTER '{cluster}' COMMENT COLUMN `object_beacon_block_root` 'Beacon block root of the decoded object (the unsigned beacon block message root), or the block root a vote is for, NULL when not exposed or object_missing is set';

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block, execution_payload_envelope, payload_attestation_message or single_attestation';

ALTER TABLE otel_cl_object_publication ON CLUSTER '{cluster}' COMMENT COLUMN `object_beacon_block_root` 'Beacon block root of the decoded object (the unsigned beacon block message root), or the block root a vote is for, NULL when not exposed or object_missing is set';

ALTER TABLE otel_cl_object_received_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `object_slot` Nullable(UInt64) COMMENT 'Slot of the decoded signed vote, NULL for block and envelope receipts' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_beacon_block_root` Nullable(FixedString(66)) COMMENT 'Beacon block root claimed by the decoded vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_fork_digest` Nullable(FixedString(10)) COMMENT 'Fork digest of the vote encoding, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_signed_vote_root` Nullable(FixedString(66)) COMMENT 'Root of the complete fork-native signed vote, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_validator_index` Nullable(UInt64) COMMENT 'Validator index of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_payload_present` Nullable(Bool) COMMENT 'Payload present flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_blob_data_available` Nullable(Bool) COMMENT 'Blob data available flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_committee_index` Nullable(UInt64) COMMENT 'Outer committee index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_attester_index` Nullable(UInt64) COMMENT 'Outer attester index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_subnet` Nullable(UInt32) COMMENT 'Observed native subnet of the single attestation, NULL when unavailable or inapplicable' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_received ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS `object_slot` Nullable(UInt64) COMMENT 'Slot of the decoded signed vote, NULL for block and envelope receipts' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_beacon_block_root` Nullable(FixedString(66)) COMMENT 'Beacon block root claimed by the decoded vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_fork_digest` Nullable(FixedString(10)) COMMENT 'Fork digest of the vote encoding, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_signed_vote_root` Nullable(FixedString(66)) COMMENT 'Root of the complete fork-native signed vote, NULL when unavailable or inapplicable' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_validator_index` Nullable(UInt64) COMMENT 'Validator index of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_payload_present` Nullable(Bool) COMMENT 'Payload present flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_blob_data_available` Nullable(Bool) COMMENT 'Blob data available flag of the individual PTC vote' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_committee_index` Nullable(UInt64) COMMENT 'Outer committee index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `object_attester_index` Nullable(UInt64) COMMENT 'Outer attester index of the single attestation' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS `attestation_subnet` Nullable(UInt32) COMMENT 'Observed native subnet of the single attestation, NULL when unavailable or inapplicable' CODEC(ZSTD(1));

ALTER TABLE otel_cl_object_received_local ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block, execution_payload_envelope, payload_attestation_message or single_attestation';

ALTER TABLE otel_cl_object_received ON CLUSTER '{cluster}' COMMENT COLUMN `object_kind` 'Object kind: beacon_block, execution_payload_envelope, payload_attestation_message or single_attestation';

CREATE TABLE IF NOT EXISTS otel_cl_attestation_subscription_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_cl_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `fork_digest` FixedString(10) COMMENT 'Fork digest of the tracked attestation topics' CODEC(ZSTD(1)),
    `subscription_seq` UInt64 COMMENT 'Capture sequence within the process, context and fork digest, starting at zero' CODEC(ZSTD(1)),
    `operation` LowCardinality(String) COMMENT 'snapshot, subscribe or unsubscribe',
    `subnets` Array(UInt32) COMMENT 'Effective subnet set for a snapshot or the single changed subnet' CODEC(ZSTD(1)),
    `observed_date_time` DateTime64(9) COMMENT 'Wall time of the effective membership observation' CODEC(DoubleDelta, ZSTD(1)),
    `observed_mono_ns` UInt64 COMMENT 'Monotonic nanoseconds of the membership observation' CODEC(ZSTD(1)),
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
COMMENT 'Each row is one eth.cl.attestation_subscription snapshot or change: the effective attestation subnet set of a process.';

CREATE TABLE IF NOT EXISTS otel_cl_attestation_subscription ON CLUSTER '{cluster}'
AS otel_cl_attestation_subscription_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_attestation_subscription_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is one eth.cl.attestation_subscription snapshot or change: the effective attestation subnet set of a process.';
