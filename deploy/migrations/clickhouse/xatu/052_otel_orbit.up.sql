CREATE TABLE IF NOT EXISTS otel_orbit_context_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time from the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq). The pair (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_orbit_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `chain_genesis_validators_root` FixedString(66) COMMENT 'Root of genesis validators for the chain' CODEC(ZSTD(1)),
    `chain_genesis_time_unix_seconds` UInt64 COMMENT 'UTC genesis time in Unix seconds' CODEC(ZSTD(1)),
    `chain_slot_duration_ns` UInt64 COMMENT 'Effective slot duration in nanoseconds' CODEC(ZSTD(1)),
    `fork_digest` FixedString(10) COMMENT 'Effective fork digest in this context' CODEC(ZSTD(1)),
    `client_revision` LowCardinality(String) COMMENT 'Revision of the emitting client build',
    `instrumentation_revision` LowCardinality(String) COMMENT 'Revision of the Orbit instrumentation',
    `deployment_ref` LowCardinality(String) COMMENT 'Operator-provided deployment reference',
    `clock_source_process_id` LowCardinality(String) COMMENT 'Source clock process UUID',
    `clock_wall_resolution_ns` UInt64 COMMENT 'Declared wall clock resolution in nanoseconds' CODEC(ZSTD(1)),
    `clock_monotonic_resolution_ns` UInt64 COMMENT 'Declared monotonic clock resolution in nanoseconds' CODEC(ZSTD(1)),
    `clock_monotonic_origin` LowCardinality(String) COMMENT 'Declared process monotonic origin',
    `duty_hook_status` LowCardinality(String) COMMENT 'Availability of the duty measurement hook',
    `duty_hook_description` String COMMENT 'Actual duty measurement boundary and coverage' CODEC(ZSTD(1)),
    `packing_hook_status` LowCardinality(String) COMMENT 'Availability of the packing measurement hook',
    `packing_hook_description` String COMMENT 'Actual packing measurement boundary and coverage' CODEC(ZSTD(1)),
    `verification_hook_status` LowCardinality(String) COMMENT 'Availability of the verification measurement hook',
    `verification_hook_description` String COMMENT 'Actual verification measurement boundary and coverage' CODEC(ZSTD(1)),
    `signature_limits_total` UInt64 COMMENT 'Effective combined cap for ordinary attestation and attester-slashing signatures' CODEC(ZSTD(1)),
    `signature_limits_orbit` UInt64 COMMENT 'Effective Orbit subcap for ordinary attestation signatures' CODEC(ZSTD(1)),
    `signature_limits_attester_slashing` UInt64 COMMENT 'Effective attester-slashing signature subcap' CODEC(ZSTD(1)),
    `signature_limits_xmss_signature_bytes` UInt64 COMMENT 'Effective XMSS bytes per signature' CODEC(ZSTD(1)),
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
COMMENT 'Each row is one eth.orbit.context event establishing one immutable chain, signature limit, clock and hook context on the emitting process.';

CREATE TABLE IF NOT EXISTS otel_orbit_context ON CLUSTER '{cluster}'
AS otel_orbit_context_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_orbit_context_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is one eth.orbit.context event establishing one immutable chain, signature limit, clock and hook context on the emitting process.';

CREATE TABLE IF NOT EXISTS otel_orbit_duty_scheduled_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time from the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq). The pair (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_orbit_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `duty_process_id` LowCardinality(String) COMMENT 'Proposal duty owning process UUID',
    `duty_id` String COMMENT 'Proposal duty opaque process-local ID' CODEC(ZSTD(1)),
    `revision` UInt64 COMMENT 'Zero-based revision of the proposal duty' CODEC(ZSTD(1)),
    `slot` UInt64 COMMENT 'Slot of the proposal duty or block' CODEC(ZSTD(1)),
    `proposer_index` UInt64 COMMENT 'Validator index assigned to propose in this slot' CODEC(ZSTD(1)),
    `known_date_time` DateTime64(9) COMMENT 'Actual discovery of this duty revision, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `known_mono_ns` UInt64 COMMENT 'Actual discovery of this duty revision, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `known_process_id` LowCardinality(String) COMMENT 'Actual discovery of this duty revision, source clock process UUID',
    `scheduled_publish_date_time` DateTime64(9) COMMENT 'Nominal publication target, source UTC at nanosecond precision' CODEC(ZSTD(1)),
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
COMMENT 'Each row is one eth.orbit.duty_scheduled event for discovery or revision of one actual local proposal duty.';

CREATE TABLE IF NOT EXISTS otel_orbit_duty_scheduled ON CLUSTER '{cluster}'
AS otel_orbit_duty_scheduled_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_orbit_duty_scheduled_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is one eth.orbit.duty_scheduled event for discovery or revision of one actual local proposal duty.';

CREATE TABLE IF NOT EXISTS otel_orbit_duty_completed_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time from the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq). The pair (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_orbit_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `duty_process_id` LowCardinality(String) COMMENT 'Proposal duty owning process UUID',
    `duty_id` String COMMENT 'Proposal duty opaque process-local ID' CODEC(ZSTD(1)),
    `revision` UInt64 COMMENT 'Zero-based revision of the proposal duty' CODEC(ZSTD(1)),
    `slot` UInt64 COMMENT 'Slot of the proposal duty or block' CODEC(ZSTD(1)),
    `proposer_index` UInt64 COMMENT 'Validator index assigned to propose in this slot' CODEC(ZSTD(1)),
    `closed_date_time` DateTime64(9) COMMENT 'Actual terminal or bounded observation point, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `closed_mono_ns` UInt64 COMMENT 'Actual terminal or bounded observation point, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `closed_process_id` LowCardinality(String) COMMENT 'Actual terminal or bounded observation point, source clock process UUID',
    `closed_cause` LowCardinality(String) COMMENT 'Resolved, expired or interrupted observation',
    `outcome` LowCardinality(String) COMMENT 'Outcome of this observation',
    `reason` LowCardinality(String) COMMENT 'Bounded reason for the observed outcome',
    `error_type` Nullable(String) COMMENT 'OTLP error.type for a reported failure, NULL otherwise',
    `proposal_attempt_process_id` Nullable(String) COMMENT 'Selected or terminal proposal construction attempt owning process UUID',
    `proposal_attempt_id` Nullable(String) COMMENT 'Selected or terminal proposal construction attempt opaque process-local ID',
    `proposal_attempt_missing` Nullable(String) COMMENT 'Selected or terminal proposal construction attempt missing reason',
    `block_root` Nullable(FixedString(66)) COMMENT 'Beacon message root of the actual signed output' CODEC(ZSTD(1)),
    `block_root_missing` Nullable(String) COMMENT 'Beacon message root of the actual signed output missing reason',
    `cl_publication_process_id` Nullable(String) COMMENT 'Corresponding CL publication attempt owning process UUID',
    `cl_publication_id` Nullable(String) COMMENT 'Corresponding CL publication attempt opaque process-local ID',
    `cl_publication_missing` Nullable(String) COMMENT 'Corresponding CL publication attempt missing reason',
    `published_at_date_time` Nullable(DateTime64(9)) COMMENT 'Actual invocation of an accepted whole-object publication, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `published_at_mono_ns` Nullable(UInt64) COMMENT 'Actual invocation of an accepted whole-object publication, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `published_at_process_id` Nullable(String) COMMENT 'Actual invocation of an accepted whole-object publication, source clock process UUID',
    `published_at_missing` Nullable(String) COMMENT 'Actual invocation of an accepted whole-object publication missing reason',
    `deadline_date_time` Nullable(DateTime64(9)) COMMENT 'Actual cutoff causing a missed_deadline, source UTC at nanosecond precision' CODEC(ZSTD(1)),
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
COMMENT 'Each row is one eth.orbit.duty_completed event for terminal or bounded closure of one recorded duty revision, with observed attempts and publication evidence.';

CREATE TABLE IF NOT EXISTS otel_orbit_duty_completed ON CLUSTER '{cluster}'
AS otel_orbit_duty_completed_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_orbit_duty_completed_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is one eth.orbit.duty_completed event for terminal or bounded closure of one recorded duty revision, with observed attempts and publication evidence.';

CREATE TABLE IF NOT EXISTS otel_orbit_proposal_attempt_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time from the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq). The pair (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_orbit_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `attempt_process_id` LowCardinality(String) COMMENT 'Proposal construction attempt owning process UUID',
    `attempt_id` String COMMENT 'Proposal construction attempt opaque process-local ID' CODEC(ZSTD(1)),
    `duty_process_id` Nullable(String) COMMENT 'Exactly linked proposal duty owning process UUID',
    `duty_id` Nullable(String) COMMENT 'Exactly linked proposal duty opaque process-local ID',
    `duty_missing` Nullable(String) COMMENT 'Exactly linked proposal duty missing reason',
    `duty_revision` Nullable(UInt64) COMMENT 'Exactly linked duty revision' CODEC(ZSTD(1)),
    `slot` UInt64 COMMENT 'Slot of the proposal duty or block' CODEC(ZSTD(1)),
    `proposer_index` UInt64 COMMENT 'Validator index assigned to propose in this slot' CODEC(ZSTD(1)),
    `closed_date_time` DateTime64(9) COMMENT 'Actual terminal or bounded observation point, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `closed_mono_ns` UInt64 COMMENT 'Actual terminal or bounded observation point, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `closed_process_id` LowCardinality(String) COMMENT 'Actual terminal or bounded observation point, source clock process UUID',
    `closed_cause` LowCardinality(String) COMMENT 'Resolved, expired or interrupted observation',
    `outcome` LowCardinality(String) COMMENT 'Outcome of this observation',
    `reason` LowCardinality(String) COMMENT 'Bounded reason for the observed outcome',
    `error_type` Nullable(String) COMMENT 'OTLP error.type for a reported failure, NULL otherwise',
    `parent_root` Nullable(FixedString(66)) COMMENT 'Parent beacon block root chosen for this attempt, including on failed builds' CODEC(ZSTD(1)),
    `parent_root_missing` Nullable(String) COMMENT 'Parent beacon block root chosen for this attempt, including on failed builds missing reason',
    `candidate_root` Nullable(FixedString(66)) COMMENT 'Beacon message root of the constructed unsigned candidate' CODEC(ZSTD(1)),
    `candidate_root_missing` Nullable(String) COMMENT 'Beacon message root of the constructed unsigned candidate missing reason',
    `packing_selection_cut_date_time` Nullable(DateTime64(9)) COMMENT 'Actual packing input snapshot cut, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `packing_selection_cut_mono_ns` Nullable(UInt64) COMMENT 'Actual packing input snapshot cut, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `packing_selection_cut_process_id` Nullable(String) COMMENT 'Actual packing input snapshot cut, source clock process UUID',
    `packing_selection_cut_missing` Nullable(String) COMMENT 'Actual packing input snapshot cut missing reason',
    `packing_started_date_time` Nullable(DateTime64(9)) COMMENT 'Start of the ordinary attestation packer call, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `packing_started_mono_ns` Nullable(UInt64) COMMENT 'Start of the ordinary attestation packer call, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `packing_started_process_id` Nullable(String) COMMENT 'Start of the ordinary attestation packer call, source clock process UUID',
    `packing_started_missing` Nullable(String) COMMENT 'Start of the ordinary attestation packer call missing reason',
    `packing_finished_date_time` Nullable(DateTime64(9)) COMMENT 'Resolution of the ordinary attestation packer call, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `packing_finished_mono_ns` Nullable(UInt64) COMMENT 'Resolution of the ordinary attestation packer call, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `packing_finished_process_id` Nullable(String) COMMENT 'Resolution of the ordinary attestation packer call, source clock process UUID',
    `packing_finished_missing` Nullable(String) COMMENT 'Resolution of the ordinary attestation packer call missing reason',
    `packing_outcome` LowCardinality(String) COMMENT 'Outcome of the packing phase',
    `packing_eligible_scope` LowCardinality(String) COMMENT 'Whether all snapshot candidates or only examined candidates were assessed',
    `packing_eligible_core` Nullable(UInt64) COMMENT 'Distinct assessed eligible core signature candidates at target epoch' CODEC(ZSTD(1)),
    `packing_eligible_core_missing` Nullable(String) COMMENT 'Distinct assessed eligible core signature candidates at target epoch missing reason',
    `packing_eligible_orbit` Nullable(UInt64) COMMENT 'Distinct assessed eligible Orbit signature candidates at target epoch' CODEC(ZSTD(1)),
    `packing_eligible_orbit_missing` Nullable(String) COMMENT 'Distinct assessed eligible Orbit signature candidates at target epoch missing reason',
    `packing_selected_core` Nullable(UInt64) COMMENT 'Core signatures in the final ordinary packing result at target epoch' CODEC(ZSTD(1)),
    `packing_selected_core_missing` Nullable(String) COMMENT 'Core signatures in the final ordinary packing result at target epoch missing reason',
    `packing_selected_orbit` Nullable(UInt64) COMMENT 'Orbit signatures in the final ordinary packing result at target epoch' CODEC(ZSTD(1)),
    `packing_selected_orbit_missing` Nullable(String) COMMENT 'Orbit signatures in the final ordinary packing result at target epoch missing reason',
    `packing_attester_slashing_selected` Nullable(UInt64) COMMENT 'Individual signatures from both indexed sides of selected attester slashings' CODEC(ZSTD(1)),
    `packing_attester_slashing_selected_missing` Nullable(String) COMMENT 'Individual signatures from both indexed sides of selected attester slashings missing reason',
    `packing_attester_slashing_reserved` Nullable(UInt64) COMMENT 'Signature slots reserved for attester slashings within the combined budget' CODEC(ZSTD(1)),
    `packing_attester_slashing_reserved_missing` Nullable(String) COMMENT 'Signature slots reserved for attester slashings within the combined budget missing reason',
    `packing_ordinary_limit` Nullable(UInt64) COMMENT 'Effective ordinary signature limit after slashing reservation and local policy' CODEC(ZSTD(1)),
    `packing_ordinary_limit_missing` Nullable(String) COMMENT 'Effective ordinary signature limit after slashing reservation and local policy missing reason',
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
COMMENT 'Each row is one eth.orbit.proposal_attempt event for one construction attempt, with ordinary attestation selection and the associated attester-slashing budget.';

CREATE TABLE IF NOT EXISTS otel_orbit_proposal_attempt ON CLUSTER '{cluster}'
AS otel_orbit_proposal_attempt_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_orbit_proposal_attempt_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is one eth.orbit.proposal_attempt event for one construction attempt, with ordinary attestation selection and the associated attester-slashing budget.';

CREATE TABLE IF NOT EXISTS otel_orbit_block_verification_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time from the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id), shared by an associated beacon node and validator client',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq). The pair (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_orbit_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live gossip and actual duties, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.6',
    `attempt_process_id` LowCardinality(String) COMMENT 'Local decoded-block validation attempt owning process UUID',
    `attempt_id` String COMMENT 'Local decoded-block validation attempt opaque process-local ID' CODEC(ZSTD(1)),
    `slot` UInt64 COMMENT 'Slot of the proposal duty or block' CODEC(ZSTD(1)),
    `block_root` Nullable(FixedString(66)) COMMENT 'Beacon message root of the decoded block' CODEC(ZSTD(1)),
    `block_root_missing` Nullable(String) COMMENT 'Beacon message root of the decoded block missing reason',
    `cl_processing_process_id` Nullable(String) COMMENT 'Causal CL block processing attempt owning process UUID',
    `cl_processing_id` Nullable(String) COMMENT 'Causal CL block processing attempt opaque process-local ID',
    `cl_processing_missing` Nullable(String) COMMENT 'Causal CL block processing attempt missing reason',
    `closed_date_time` DateTime64(9) COMMENT 'Actual terminal or bounded observation point, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `closed_mono_ns` UInt64 COMMENT 'Actual terminal or bounded observation point, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `closed_process_id` LowCardinality(String) COMMENT 'Actual terminal or bounded observation point, source clock process UUID',
    `closed_cause` LowCardinality(String) COMMENT 'Resolved, expired or interrupted observation',
    `outcome` LowCardinality(String) COMMENT 'Outcome of this observation',
    `reason` LowCardinality(String) COMMENT 'Bounded reason for the observed outcome',
    `error_type` Nullable(String) COMMENT 'OTLP error.type for a reported failure, NULL otherwise',
    `started_date_time` Nullable(DateTime64(9)) COMMENT 'First ordinary attestation signature check or cache decision, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `started_mono_ns` Nullable(UInt64) COMMENT 'First ordinary attestation signature check or cache decision, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `started_process_id` Nullable(String) COMMENT 'First ordinary attestation signature check or cache decision, source clock process UUID',
    `started_missing` Nullable(String) COMMENT 'First ordinary attestation signature check or cache decision missing reason',
    `finished_date_time` Nullable(DateTime64(9)) COMMENT 'Resolution of the ordinary attestation signature verification phase, source UTC at nanosecond precision' CODEC(ZSTD(1)),
    `finished_mono_ns` Nullable(UInt64) COMMENT 'Resolution of the ordinary attestation signature verification phase, source monotonic nanoseconds' CODEC(ZSTD(1)),
    `finished_process_id` Nullable(String) COMMENT 'Resolution of the ordinary attestation signature verification phase, source clock process UUID',
    `finished_missing` Nullable(String) COMMENT 'Resolution of the ordinary attestation signature verification phase missing reason',
    `counts_coverage` LowCardinality(String) COMMENT 'Coverage of attributable verification counters',
    `input_signatures` Nullable(UInt64) COMMENT 'Ordinary attestation signature positions in the decoded block' CODEC(ZSTD(1)),
    `input_signatures_missing` Nullable(String) COMMENT 'Ordinary attestation signature positions in the decoded block missing reason',
    `fresh_verifications` Nullable(UInt64) COMMENT 'Positions that actually began fresh XMSS verification, including invalid signatures' CODEC(ZSTD(1)),
    `fresh_verifications_missing` Nullable(String) COMMENT 'Positions that actually began fresh XMSS verification, including invalid signatures missing reason',
    `cache_hits` Nullable(UInt64) COMMENT 'Positions discharged by a known earlier successful verification of the same key, signing message and signature' CODEC(ZSTD(1)),
    `cache_hits_missing` Nullable(String) COMMENT 'Positions discharged by a known earlier successful verification of the same key, signing message and signature missing reason',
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
COMMENT 'Each row is one eth.orbit.block_verification event for one local decoded-block validation attempt, measuring only ordinary attestation signature positions and their verification phase.';

CREATE TABLE IF NOT EXISTS otel_orbit_block_verification ON CLUSTER '{cluster}'
AS otel_orbit_block_verification_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_orbit_block_verification_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is one eth.orbit.block_verification event for one local decoded-block validation attempt, measuring only ordinary attestation signature positions and their verification phase.';
