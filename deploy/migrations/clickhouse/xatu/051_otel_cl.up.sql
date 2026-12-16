-- eth.cl.* client telemetry events received by sentries over OTLP logs. One table per event, and a row is one event,
-- identified across export retries by (process_id, event_seq).

CREATE TABLE IF NOT EXISTS otel_cl_context_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id)',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID. Every clock point and local reference of the event belongs to this process',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context ID within process_id (eth.telemetry.context_id), the otel_cl_object_* tables reference this row on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live traffic, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.3',
    `genesis_validators_root` FixedString(66) COMMENT 'Genesis validators root of the chain' CODEC(ZSTD(1)),
    `genesis_date_time` DateTime COMMENT 'Genesis time of the chain' CODEC(ZSTD(1)),
    `slot_duration_ns` UInt64 COMMENT 'Slot duration in nanoseconds' CODEC(ZSTD(1)),
    `client_revision` LowCardinality(String) COMMENT 'Client source revision',
    `instrumentation_revision` String COMMENT 'Instrumentation revision' CODEC(ZSTD(1)),
    `protocol` LowCardinality(String) COMMENT 'Dissemination protocol, gossipsub for the initial control',
    `protocol_variant` LowCardinality(String) COMMENT 'Experiment configuration of the dissemination protocol',
    `gossip_id_rule` LowCardinality(String) COMMENT 'Pinned gossip ID algorithm, version and encoding, or not_applicable',
    `deployment_ref` String COMMENT 'Reference to the operator deployment metadata of the node' CODEC(ZSTD(1)),
    `wall_resolution_ns` UInt64 COMMENT 'Resolution of the wall clock in nanoseconds' CODEC(ZSTD(1)),
    `monotonic_resolution_ns` UInt64 COMMENT 'Resolution of the monotonic clock in nanoseconds' CODEC(ZSTD(1)),
    `monotonic_origin` String COMMENT 'Origin of the monotonic clock within process_id' CODEC(ZSTD(1)),
    `block_handoff_status` LowCardinality(String) COMMENT 'Coverage of beacon_block publication handoff hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_handoff_description` String COMMENT 'Code locations and semantics of the beacon_block publication handoff hooks' CODEC(ZSTD(1)),
    `block_network_result_status` LowCardinality(String) COMMENT 'Coverage of beacon_block networking library publication result hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_network_result_description` String COMMENT 'Code locations and semantics of the beacon_block networking library publication result hooks' CODEC(ZSTD(1)),
    `block_receipt_status` LowCardinality(String) COMMENT 'Coverage of beacon_block first complete receipt hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_receipt_description` String COMMENT 'Code locations and semantics of the beacon_block first complete receipt hooks' CODEC(ZSTD(1)),
    `block_decode_status` LowCardinality(String) COMMENT 'Coverage of beacon_block decode hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_decode_description` String COMMENT 'Code locations and semantics of the beacon_block decode hooks' CODEC(ZSTD(1)),
    `block_validation_status` LowCardinality(String) COMMENT 'Coverage of beacon_block application validation hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_validation_description` String COMMENT 'Code locations and semantics of the beacon_block application validation hooks' CODEC(ZSTD(1)),
    `block_import_status` LowCardinality(String) COMMENT 'Coverage of beacon_block import hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_import_description` String COMMENT 'Code locations and semantics of the beacon_block import hooks' CODEC(ZSTD(1)),
    `block_payload_available_status` LowCardinality(String) COMMENT 'Coverage of beacon_block payload availability hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_payload_available_description` String COMMENT 'Code locations and semantics of the beacon_block payload availability hooks' CODEC(ZSTD(1)),
    `block_execution_validation_status` LowCardinality(String) COMMENT 'Coverage of beacon_block execution layer result hooks: available, not_exposed or not_applicable, empty when the context declares no beacon_block coverage',
    `block_execution_validation_description` String COMMENT 'Code locations and semantics of the beacon_block execution layer result hooks' CODEC(ZSTD(1)),
    `block_receipt_after_decompression` LowCardinality(String) COMMENT 'Whether beacon_block receipt is captured after decompression: yes, no or unknown',
    `block_receipt_after_deduplication` LowCardinality(String) COMMENT 'Whether beacon_block receipt is captured after deduplication: yes, no or unknown',
    `block_receipt_after_validation_queue` LowCardinality(String) COMMENT 'Whether beacon_block receipt is captured after validation queue: yes, no or unknown',
    `block_receive_sources` Array(LowCardinality(String)) COMMENT 'Instrumented beacon_block receive sources: gossip, rpc, api, self or replay' CODEC(ZSTD(1)),
    `block_publication_roles` Array(LowCardinality(String)) COMMENT 'Instrumented beacon_block publication roles: originator, api_submission, republication or unknown' CODEC(ZSTD(1)),
    `envelope_handoff_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope publication handoff hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_handoff_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope publication handoff hooks' CODEC(ZSTD(1)),
    `envelope_network_result_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope networking library publication result hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_network_result_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope networking library publication result hooks' CODEC(ZSTD(1)),
    `envelope_receipt_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope first complete receipt hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_receipt_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope first complete receipt hooks' CODEC(ZSTD(1)),
    `envelope_decode_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope decode hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_decode_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope decode hooks' CODEC(ZSTD(1)),
    `envelope_validation_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope application validation hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_validation_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope application validation hooks' CODEC(ZSTD(1)),
    `envelope_import_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope import hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_import_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope import hooks' CODEC(ZSTD(1)),
    `envelope_payload_available_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope payload availability hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_payload_available_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope payload availability hooks' CODEC(ZSTD(1)),
    `envelope_execution_validation_status` LowCardinality(String) COMMENT 'Coverage of execution_payload_envelope execution layer result hooks: available, not_exposed or not_applicable, empty when the context declares no execution_payload_envelope coverage',
    `envelope_execution_validation_description` String COMMENT 'Code locations and semantics of the execution_payload_envelope execution layer result hooks' CODEC(ZSTD(1)),
    `envelope_receipt_after_decompression` LowCardinality(String) COMMENT 'Whether execution_payload_envelope receipt is captured after decompression: yes, no or unknown',
    `envelope_receipt_after_deduplication` LowCardinality(String) COMMENT 'Whether execution_payload_envelope receipt is captured after deduplication: yes, no or unknown',
    `envelope_receipt_after_validation_queue` LowCardinality(String) COMMENT 'Whether execution_payload_envelope receipt is captured after validation queue: yes, no or unknown',
    `envelope_receive_sources` Array(LowCardinality(String)) COMMENT 'Instrumented execution_payload_envelope receive sources: gossip, rpc, api, self or replay' CODEC(ZSTD(1)),
    `envelope_publication_roles` Array(LowCardinality(String)) COMMENT 'Instrumented execution_payload_envelope publication roles: originator, api_submission, republication or unknown' CODEC(ZSTD(1)),
    `dedup_slots` UInt64 COMMENT 'Slots for which first receipts are deduplicated' CODEC(ZSTD(1)),
    `max_tracked_receipts` UInt64 COMMENT 'Maximum receipts the process tracks' CODEC(ZSTD(1)),
    `summary_timeout_slots` UInt64 COMMENT 'Slots after admission or handoff by which a lifecycle summary closes' CODEC(ZSTD(1)),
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
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
COMMENT 'Each row is an eth.cl.context event: the immutable chain, client, clock and hook coverage of one emitting process for consensus object timing, referenced by context_id from the other otel_cl_object_* tables.';

CREATE TABLE IF NOT EXISTS otel_cl_context ON CLUSTER '{cluster}'
AS otel_cl_context_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_context_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is an eth.cl.context event: the immutable chain, client, clock and hook coverage of one emitting process for consensus object timing, referenced by context_id from the other otel_cl_object_* tables.';

CREATE TABLE IF NOT EXISTS otel_cl_object_published_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id)',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID. Every clock point and local reference of the event belongs to this process',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_cl_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live traffic, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.3',
    `publication_id` String COMMENT 'Process-local ID of this publication attempt' CODEC(ZSTD(1)),
    `object_kind` LowCardinality(String) COMMENT 'Object kind: beacon_block or execution_payload_envelope',
    `object_missing` LowCardinality(String) COMMENT 'Why the object has no decoded identity: not_decoded or not_exposed, empty when the object_* columns are set',
    `object_slot` Nullable(UInt64) COMMENT 'Slot of the decoded object, NULL when object_missing is set' CODEC(ZSTD(1)),
    `object_beacon_block_root` Nullable(FixedString(66)) COMMENT 'Beacon block root of the decoded object (the unsigned beacon block message root), NULL when not exposed or object_missing is set' CODEC(ZSTD(1)),
    `object_proposer_index` Nullable(UInt64) COMMENT 'Proposer index of a decoded beacon block, NULL for envelopes or when object_missing is set' CODEC(ZSTD(1)),
    `object_builder_index` Nullable(UInt64) COMMENT 'Builder index of a decoded execution payload envelope, 18446744073709551615 for a self-built payload, NULL for blocks or when object_missing is set' CODEC(ZSTD(1)),
    `object_execution_block_hash` Nullable(FixedString(66)) COMMENT 'Execution block hash of a decoded execution payload envelope, NULL for blocks, when not exposed or when object_missing is set' CODEC(ZSTD(1)),
    `object_signed_envelope_root` Nullable(FixedString(66)) COMMENT 'Signed envelope SSZ root of a decoded execution payload envelope, NULL for blocks, when not exposed or when object_missing is set' CODEC(ZSTD(1)),
    `message_topic` LowCardinality(String) COMMENT 'Full gossip topic of the message, empty when message_missing is set',
    `message_gossip_id` String COMMENT 'Gossip ID of the message from the networking stack, lowercase 0x hex, empty when message_missing is set' CODEC(ZSTD(1)),
    `message_missing` LowCardinality(String) COMMENT 'Why the event has no gossip identity: not_exposed or not_applicable, empty when it has one',
    `role` LowCardinality(String) COMMENT 'Publication role: originator, api_submission, republication or unknown',
    `origin_basis` LowCardinality(String) COMMENT 'Evidence that the process originated the object: local_duty, configured_producer or unknown',
    `origin_reference` String COMMENT 'Opaque reference to the local duty or configured producer, empty when origin_basis is unknown' CODEC(ZSTD(1)),
    `handoff_date_time` DateTime64(9) COMMENT 'Handoff to the dissemination implementation before its encoding and queueing: UTC time, nanosecond precision' CODEC(ZSTD(1)),
    `handoff_mono_ns` UInt64 COMMENT 'Handoff to the dissemination implementation before its encoding and queueing: monotonic nanoseconds from the monotonic origin of process_id' CODEC(ZSTD(1)),
    `invoked_date_time` Nullable(DateTime64(9)) COMMENT 'Networking library publication invocation: UTC time, nanosecond precision, NULL when invoked_missing is set' CODEC(ZSTD(1)),
    `invoked_mono_ns` Nullable(UInt64) COMMENT 'Networking library publication invocation: monotonic nanoseconds from the monotonic origin of process_id, NULL when invoked_missing is set' CODEC(ZSTD(1)),
    `invoked_missing` LowCardinality(String) COMMENT 'Networking library publication invocation: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `returned_date_time` Nullable(DateTime64(9)) COMMENT 'Networking library publication result: UTC time, nanosecond precision, NULL when returned_missing is set' CODEC(ZSTD(1)),
    `returned_mono_ns` Nullable(UInt64) COMMENT 'Networking library publication result: monotonic nanoseconds from the monotonic origin of process_id, NULL when returned_missing is set' CODEC(ZSTD(1)),
    `returned_missing` LowCardinality(String) COMMENT 'Networking library publication result: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `terminal_date_time` DateTime64(9) COMMENT 'Close of the publication lifecycle: UTC time, nanosecond precision' CODEC(ZSTD(1)),
    `terminal_mono_ns` UInt64 COMMENT 'Close of the publication lifecycle: monotonic nanoseconds from the monotonic origin of process_id' CODEC(ZSTD(1)),
    `outcome` LowCardinality(String) COMMENT 'Publication outcome: accepted, failed, duplicate_suppressed or not_observed',
    `reason` LowCardinality(String) COMMENT 'Bounded outcome reason, none on success',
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
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
COMMENT 'Each row is an eth.cl.object_published event: one local handoff of a signed beacon block or execution payload envelope to the dissemination implementation and its networking result, including failures.';

CREATE TABLE IF NOT EXISTS otel_cl_object_published ON CLUSTER '{cluster}'
AS otel_cl_object_published_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_object_published_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is an eth.cl.object_published event: one local handoff of a signed beacon block or execution payload envelope to the dissemination implementation and its networking result, including failures.';

CREATE TABLE IF NOT EXISTS otel_cl_object_received_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id)',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID. Every clock point and local reference of the event belongs to this process',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_cl_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live traffic, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.3',
    `receipt_id` String COMMENT 'Process-local ID of this receipt, referenced by otel_cl_object_processed.receipt_id' CODEC(ZSTD(1)),
    `object_kind` LowCardinality(String) COMMENT 'Object kind: beacon_block or execution_payload_envelope',
    `message_topic` LowCardinality(String) COMMENT 'Full gossip topic of the message, empty when message_missing is set',
    `message_gossip_id` String COMMENT 'Gossip ID of the message from the networking stack, lowercase 0x hex, empty when message_missing is set' CODEC(ZSTD(1)),
    `message_missing` LowCardinality(String) COMMENT 'Why the event has no gossip identity: not_exposed or not_applicable, empty when it has one',
    `source` LowCardinality(String) COMMENT 'Receive source: gossip, rpc, api, self or replay',
    `received_date_time` DateTime64(9) COMMENT 'First complete application delivery: UTC time, nanosecond precision' CODEC(ZSTD(1)),
    `received_mono_ns` UInt64 COMMENT 'First complete application delivery: monotonic nanoseconds from the monotonic origin of process_id' CODEC(ZSTD(1)),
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
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
COMMENT 'Each row is an eth.cl.object_received event: the first complete application delivery of a beacon block or execution payload envelope, before application validation.';

CREATE TABLE IF NOT EXISTS otel_cl_object_received ON CLUSTER '{cluster}'
AS otel_cl_object_received_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_object_received_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is an eth.cl.object_received event: the first complete application delivery of a beacon block or execution payload envelope, before application validation.';

CREATE TABLE IF NOT EXISTS otel_cl_object_processed_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id)',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID. Every clock point and local reference of the event belongs to this process',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_cl_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live traffic, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.3',
    `attempt_id` String COMMENT 'Process-local ID of this processing attempt' CODEC(ZSTD(1)),
    `receipt_id` String COMMENT 'Process-local ID of the original receipt, see otel_cl_object_received.receipt_id' CODEC(ZSTD(1)),
    `object_kind` LowCardinality(String) COMMENT 'Object kind: beacon_block or execution_payload_envelope',
    `object_missing` LowCardinality(String) COMMENT 'Why the object has no decoded identity: not_decoded or not_exposed, empty when the object_* columns are set',
    `object_slot` Nullable(UInt64) COMMENT 'Slot of the decoded object, NULL when object_missing is set' CODEC(ZSTD(1)),
    `object_beacon_block_root` Nullable(FixedString(66)) COMMENT 'Beacon block root of the decoded object (the unsigned beacon block message root), NULL when not exposed or object_missing is set' CODEC(ZSTD(1)),
    `object_proposer_index` Nullable(UInt64) COMMENT 'Proposer index of a decoded beacon block, NULL for envelopes or when object_missing is set' CODEC(ZSTD(1)),
    `object_builder_index` Nullable(UInt64) COMMENT 'Builder index of a decoded execution payload envelope, 18446744073709551615 for a self-built payload, NULL for blocks or when object_missing is set' CODEC(ZSTD(1)),
    `object_execution_block_hash` Nullable(FixedString(66)) COMMENT 'Execution block hash of a decoded execution payload envelope, NULL for blocks, when not exposed or when object_missing is set' CODEC(ZSTD(1)),
    `object_signed_envelope_root` Nullable(FixedString(66)) COMMENT 'Signed envelope SSZ root of a decoded execution payload envelope, NULL for blocks, when not exposed or when object_missing is set' CODEC(ZSTD(1)),
    `message_topic` LowCardinality(String) COMMENT 'Full gossip topic of the message, empty when message_missing is set',
    `message_gossip_id` String COMMENT 'Gossip ID of the message from the networking stack, lowercase 0x hex, empty when message_missing is set' CODEC(ZSTD(1)),
    `message_missing` LowCardinality(String) COMMENT 'Why the event has no gossip identity: not_exposed or not_applicable, empty when it has one',
    `admitted_date_time` DateTime64(9) COMMENT 'Submission of this attempt to its processing queue: UTC time, nanosecond precision' CODEC(ZSTD(1)),
    `admitted_mono_ns` UInt64 COMMENT 'Submission of this attempt to its processing queue: monotonic nanoseconds from the monotonic origin of process_id' CODEC(ZSTD(1)),
    `decode_started_date_time` Nullable(DateTime64(9)) COMMENT 'Decode start: UTC time, nanosecond precision, NULL when decode_started_missing is set' CODEC(ZSTD(1)),
    `decode_started_mono_ns` Nullable(UInt64) COMMENT 'Decode start: monotonic nanoseconds from the monotonic origin of process_id, NULL when decode_started_missing is set' CODEC(ZSTD(1)),
    `decode_started_missing` LowCardinality(String) COMMENT 'Decode start: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `decode_finished_date_time` Nullable(DateTime64(9)) COMMENT 'Decode finish: UTC time, nanosecond precision, NULL when decode_finished_missing is set' CODEC(ZSTD(1)),
    `decode_finished_mono_ns` Nullable(UInt64) COMMENT 'Decode finish: monotonic nanoseconds from the monotonic origin of process_id, NULL when decode_finished_missing is set' CODEC(ZSTD(1)),
    `decode_finished_missing` LowCardinality(String) COMMENT 'Decode finish: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `validation_started_date_time` Nullable(DateTime64(9)) COMMENT 'Application validation start: UTC time, nanosecond precision, NULL when validation_started_missing is set' CODEC(ZSTD(1)),
    `validation_started_mono_ns` Nullable(UInt64) COMMENT 'Application validation start: monotonic nanoseconds from the monotonic origin of process_id, NULL when validation_started_missing is set' CODEC(ZSTD(1)),
    `validation_started_missing` LowCardinality(String) COMMENT 'Application validation start: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `validation_finished_date_time` Nullable(DateTime64(9)) COMMENT 'Application validation finish: UTC time, nanosecond precision, NULL when validation_finished_missing is set' CODEC(ZSTD(1)),
    `validation_finished_mono_ns` Nullable(UInt64) COMMENT 'Application validation finish: monotonic nanoseconds from the monotonic origin of process_id, NULL when validation_finished_missing is set' CODEC(ZSTD(1)),
    `validation_finished_missing` LowCardinality(String) COMMENT 'Application validation finish: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `terminal_date_time` DateTime64(9) COMMENT 'Close of the processing summary: UTC time, nanosecond precision' CODEC(ZSTD(1)),
    `terminal_mono_ns` UInt64 COMMENT 'Close of the processing summary: monotonic nanoseconds from the monotonic origin of process_id' CODEC(ZSTD(1)),
    `outcome` LowCardinality(String) COMMENT 'Attempt outcome: accepted, rejected, ignored, deferred, decode_error, error, dropped, expired or cancelled',
    `reason` LowCardinality(String) COMMENT 'Bounded outcome reason, none on success',
    `readiness_imported_date_time` Nullable(DateTime64(9)) COMMENT 'Import into the local fork choice and store by the close of this attempt: UTC time, nanosecond precision, NULL when readiness_imported_missing is set' CODEC(ZSTD(1)),
    `readiness_imported_mono_ns` Nullable(UInt64) COMMENT 'Import into the local fork choice and store by the close of this attempt: monotonic nanoseconds from the monotonic origin of process_id, NULL when readiness_imported_missing is set' CODEC(ZSTD(1)),
    `readiness_imported_missing` LowCardinality(String) COMMENT 'Import into the local fork choice and store by the close of this attempt: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `readiness_payload_available_date_time` Nullable(DateTime64(9)) COMMENT 'Envelope payload availability by the close of this attempt: UTC time, nanosecond precision, NULL when readiness_payload_available_missing is set' CODEC(ZSTD(1)),
    `readiness_payload_available_mono_ns` Nullable(UInt64) COMMENT 'Envelope payload availability by the close of this attempt: monotonic nanoseconds from the monotonic origin of process_id, NULL when readiness_payload_available_missing is set' CODEC(ZSTD(1)),
    `readiness_payload_available_missing` LowCardinality(String) COMMENT 'Envelope payload availability by the close of this attempt: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `readiness_execution_validated_date_time` Nullable(DateTime64(9)) COMMENT 'Execution layer response by the close of this attempt: UTC time, nanosecond precision, NULL when readiness_execution_validated_missing is set' CODEC(ZSTD(1)),
    `readiness_execution_validated_mono_ns` Nullable(UInt64) COMMENT 'Execution layer response by the close of this attempt: monotonic nanoseconds from the monotonic origin of process_id, NULL when readiness_execution_validated_missing is set' CODEC(ZSTD(1)),
    `readiness_execution_validated_missing` LowCardinality(String) COMMENT 'Execution layer response by the close of this attempt: why no time exists (not_reached, not_exposed or not_applicable), empty when it was captured',
    `readiness_execution_status` LowCardinality(String) COMMENT 'Execution layer status: valid, invalid, syncing, accepted, not_observed or not_applicable',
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
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
COMMENT 'Each row is an eth.cl.object_processed event: one processing attempt of a received beacon block or execution payload envelope, linked to its receipt, with a readiness snapshot at its close.';

CREATE TABLE IF NOT EXISTS otel_cl_object_processed ON CLUSTER '{cluster}'
AS otel_cl_object_processed_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_object_processed_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is an eth.cl.object_processed event: one processing attempt of a received beacon block or execution payload envelope, linked to its receipt, with a readiness snapshot at its close.';

CREATE TABLE IF NOT EXISTS otel_cl_object_stage_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id)',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID. Every clock point and local reference of the event belongs to this process',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable context within process_id (eth.telemetry.context_id), resolve it with otel_cl_context on (process_id, context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live traffic, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.3',
    `stage_id` String COMMENT 'Process-local ID of this stage result' CODEC(ZSTD(1)),
    `object_kind` LowCardinality(String) COMMENT 'Object kind: beacon_block or execution_payload_envelope',
    `object_missing` LowCardinality(String) COMMENT 'Why the object has no decoded identity: not_decoded or not_exposed, empty when the object_* columns are set',
    `object_slot` Nullable(UInt64) COMMENT 'Slot of the decoded object, NULL when object_missing is set' CODEC(ZSTD(1)),
    `object_beacon_block_root` Nullable(FixedString(66)) COMMENT 'Beacon block root of the decoded object (the unsigned beacon block message root), NULL when not exposed or object_missing is set' CODEC(ZSTD(1)),
    `object_proposer_index` Nullable(UInt64) COMMENT 'Proposer index of a decoded beacon block, NULL for envelopes or when object_missing is set' CODEC(ZSTD(1)),
    `object_builder_index` Nullable(UInt64) COMMENT 'Builder index of a decoded execution payload envelope, 18446744073709551615 for a self-built payload, NULL for blocks or when object_missing is set' CODEC(ZSTD(1)),
    `object_execution_block_hash` Nullable(FixedString(66)) COMMENT 'Execution block hash of a decoded execution payload envelope, NULL for blocks, when not exposed or when object_missing is set' CODEC(ZSTD(1)),
    `object_signed_envelope_root` Nullable(FixedString(66)) COMMENT 'Signed envelope SSZ root of a decoded execution payload envelope, NULL for blocks, when not exposed or when object_missing is set' CODEC(ZSTD(1)),
    `message_topic` LowCardinality(String) COMMENT 'Full gossip topic of the message, empty when message_missing is set',
    `message_gossip_id` String COMMENT 'Gossip ID of the message from the networking stack, lowercase 0x hex, empty when message_missing is set' CODEC(ZSTD(1)),
    `message_missing` LowCardinality(String) COMMENT 'Why the event has no gossip identity: not_exposed or not_applicable, empty when it has one',
    `related_receipt_id` String COMMENT 'Process-local ID of the receipt that owns this work, empty when related_receipt_missing is set' CODEC(ZSTD(1)),
    `related_receipt_missing` LowCardinality(String) COMMENT 'Why there is no related receipt: not_exposed or not_applicable, empty when related_receipt_id is set',
    `related_attempt_id` String COMMENT 'Process-local ID of the processing attempt that owns this work, empty when related_attempt_missing is set' CODEC(ZSTD(1)),
    `related_attempt_missing` LowCardinality(String) COMMENT 'Why there is no related attempt: not_exposed or not_applicable, empty when related_attempt_id is set',
    `stage` LowCardinality(String) COMMENT 'Stage: import, data_availability or execution',
    `observed_date_time` DateTime64(9) COMMENT 'Native stage result: UTC time, nanosecond precision' CODEC(ZSTD(1)),
    `observed_mono_ns` UInt64 COMMENT 'Native stage result: monotonic nanoseconds from the monotonic origin of process_id' CODEC(ZSTD(1)),
    `outcome` LowCardinality(String) COMMENT 'Stage outcome: success, valid, invalid, syncing, accepted, error or cancelled',
    `reason` LowCardinality(String) COMMENT 'Bounded outcome reason, none on success',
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
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
COMMENT 'Each row is an eth.cl.object_stage event: one native import, data availability or execution layer result of a beacon block or execution payload envelope, independent of processing attempts.';

CREATE TABLE IF NOT EXISTS otel_cl_object_stage ON CLUSTER '{cluster}'
AS otel_cl_object_stage_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_object_stage_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is an eth.cl.object_stage event: one native import, data availability or execution layer result of a beacon block or execution payload envelope, independent of processing attempts.';

CREATE TABLE IF NOT EXISTS otel_cl_traffic_context_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'Timestamp when the record was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(9) COMMENT 'Source event time: the OTLP LogRecord timestamp set by the emitting client, nanosecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `node_id` LowCardinality(String) COMMENT 'Operator-assigned logical node identity (resource attribute eth.node.id)',
    `service_name` LowCardinality(String) COMMENT 'Emitting service (resource attribute service.name), for example lighthouse-bn',
    `process_id` LowCardinality(String) COMMENT 'UUID the emitting process generated at start (resource attribute service.instance.id), not an OS PID. Every clock point and local reference of the event belongs to this process',
    `event_seq` UInt64 COMMENT 'Sequence number of the event within process_id (eth.telemetry.event_seq), (process_id, event_seq) identifies an event across export retries' CODEC(ZSTD(1)),
    `context_id` LowCardinality(String) COMMENT 'Immutable traffic context ID within process_id (eth.telemetry.context_id)',
    `mode` LowCardinality(String) COMMENT 'production for live traffic, experiment or replay for records from separate tooling (eth.telemetry.mode)',
    `schema_version` LowCardinality(String) COMMENT 'Telemetry schema version of the record (eth.telemetry.schema_version), for example eth.telemetry/0.3',
    `network` LowCardinality(String) COMMENT 'Network name reported by the client',
    `genesis_validators_root` FixedString(66) COMMENT 'Genesis validators root of the chain' CODEC(ZSTD(1)),
    `genesis_date_time` DateTime64(9) COMMENT 'Genesis time of the chain, nanosecond precision' CODEC(ZSTD(1)),
    `slot_duration_ns` UInt64 COMMENT 'Slot duration in nanoseconds' CODEC(ZSTD(1)),
    `client_version` LowCardinality(String) COMMENT 'Client version',
    `network_library_revision` LowCardinality(String) COMMENT 'Networking library revision, or unknown',
    `instrumentation_revision` String COMMENT 'Instrumentation revision, or unknown' CODEC(ZSTD(1)),
    `deployment_ref` String COMMENT 'Reference to the operator deployment metadata of the node, or unknown' CODEC(ZSTD(1)),
    `subscription_config_ref` String COMMENT 'Reference to the role and subscription policy of the node, or unknown' CODEC(ZSTD(1)),
    `descriptor_id` Array(UInt8) COMMENT 'ID of each accounted traffic series, in declared order' CODEC(ZSTD(1)),
    `descriptor_category` Array(LowCardinality(String)) COMMENT 'Gossip category of each descriptor: attestation, aggregate, beacon_block, execution_payload_envelope, data_availability or other_cl_gossip' CODEC(ZSTD(1)),
    `descriptor_protocol` Array(LowCardinality(String)) COMMENT 'Protocol of each descriptor, gossipsub' CODEC(ZSTD(1)),
    `descriptor_representation` Array(LowCardinality(String)) COMMENT 'Representation of each descriptor: complete_payload, partial_body or partial_metadata' CODEC(ZSTD(1)),
    `descriptor_encoding` Array(LowCardinality(String)) COMMENT 'Byte encoding of each descriptor: snappy, uncompressed or opaque' CODEC(ZSTD(1)),
    `descriptor_rx_status` Array(LowCardinality(String)) COMMENT 'RX capability of each descriptor: observed, not_exposed or not_applicable' CODEC(ZSTD(1)),
    `descriptor_rx_hook` Array(String) COMMENT 'RX hook code boundary of each descriptor, or why it is unavailable' CODEC(ZSTD(1)),
    `descriptor_rx_dispatch_before_hook` Array(String) COMMENT 'Dispatch or buffering that precedes the RX hook of each descriptor, or none or unknown' CODEC(ZSTD(1)),
    `descriptor_tx_status` Array(LowCardinality(String)) COMMENT 'TX capability of each descriptor: observed, not_exposed or not_applicable' CODEC(ZSTD(1)),
    `descriptor_tx_hook` Array(String) COMMENT 'TX hook code boundary of each descriptor, or why it is unavailable' CODEC(ZSTD(1)),
    `descriptor_tx_dispatch_before_hook` Array(String) COMMENT 'Dispatch or buffering that precedes the TX hook of each descriptor, or none or unknown' CODEC(ZSTD(1)),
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
ORDER BY (meta_network_name, event_date_time, node_id, service_name, process_id, event_seq)
COMMENT 'Each row is an eth.cl.traffic_context event: the immutable chain, client and gossip traffic hook coverage of one emitting process for gossip traffic accounting.';

CREATE TABLE IF NOT EXISTS otel_cl_traffic_context ON CLUSTER '{cluster}'
AS otel_cl_traffic_context_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'otel_cl_traffic_context_local', cityHash64(process_id, event_seq))
COMMENT 'Each row is an eth.cl.traffic_context event: the immutable chain, client and gossip traffic hook coverage of one emitting process for gossip traffic accounting.';
