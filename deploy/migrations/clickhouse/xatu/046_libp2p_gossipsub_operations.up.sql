CREATE TABLE IF NOT EXISTS libp2p_gossipsub_attester_slashing_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(3) COMMENT 'When the client received the message, with millisecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot` UInt32 COMMENT 'Slot number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot_start_date_time` DateTime COMMENT 'Start date and time of the wall clock slot when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch` UInt32 COMMENT 'Epoch number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch_start_date_time` DateTime COMMENT 'Start date and time of the wall clock epoch when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `peer_id_unique_key` Int64 COMMENT 'Unique key associated with the identifier of the peer that sent the message',
    `message_id` String COMMENT 'Identifier of the message' CODEC(ZSTD(1)),
    `message_size` UInt32 COMMENT 'Size of the message in bytes' CODEC(ZSTD(1)),
    `topic_layer` LowCardinality(String) COMMENT 'Layer of the topic in the gossipsub protocol',
    `topic_fork_digest_value` LowCardinality(String) COMMENT 'Fork digest value of the topic',
    `topic_name` LowCardinality(String) COMMENT 'Name of the topic',
    `topic_encoding` LowCardinality(String) COMMENT 'Encoding used for the topic',
    `attestation_1_attesting_indices` Array(UInt32) COMMENT 'The attesting indices from the first attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_1_signature` String COMMENT 'The signature from the first attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_1_data_beacon_block_root` FixedString(66) COMMENT 'The beacon block root from the first attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_1_data_slot` UInt32 COMMENT 'The slot number from the first attestation in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `attestation_1_data_index` UInt32 COMMENT 'The committee index from the first attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_1_data_source_epoch` UInt32 COMMENT 'The source epoch number from the first attestation in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `attestation_1_data_source_root` FixedString(66) COMMENT 'The source root from the first attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_1_data_target_epoch` UInt32 COMMENT 'The target epoch number from the first attestation in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `attestation_1_data_target_root` FixedString(66) COMMENT 'The target root from the first attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_2_attesting_indices` Array(UInt32) COMMENT 'The attesting indices from the second attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_2_signature` String COMMENT 'The signature from the second attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_2_data_beacon_block_root` FixedString(66) COMMENT 'The beacon block root from the second attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_2_data_slot` UInt32 COMMENT 'The slot number from the second attestation in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `attestation_2_data_index` UInt32 COMMENT 'The committee index from the second attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_2_data_source_epoch` UInt32 COMMENT 'The source epoch number from the second attestation in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `attestation_2_data_source_root` FixedString(66) COMMENT 'The source root from the second attestation in the slashing' CODEC(ZSTD(1)),
    `attestation_2_data_target_epoch` UInt32 COMMENT 'The target epoch number from the second attestation in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `attestation_2_data_target_root` FixedString(66) COMMENT 'The target root from the second attestation in the slashing' CODEC(ZSTD(1)),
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
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(wallclock_slot_start_date_time))
ORDER BY (meta_network_name, wallclock_slot_start_date_time, meta_client_name, peer_id_unique_key, message_id)
COMMENT 'Attester slashings received on the attester_slashing gossipsub topic, before gossip validation.';

CREATE TABLE IF NOT EXISTS libp2p_gossipsub_attester_slashing ON CLUSTER '{cluster}'
AS libp2p_gossipsub_attester_slashing_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'libp2p_gossipsub_attester_slashing_local', cityHash64(wallclock_slot_start_date_time, meta_network_name, meta_client_name, peer_id_unique_key, message_id))
COMMENT 'Attester slashings received on the attester_slashing gossipsub topic, before gossip validation.';

CREATE TABLE IF NOT EXISTS libp2p_gossipsub_proposer_slashing_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(3) COMMENT 'When the client received the message, with millisecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot` UInt32 COMMENT 'Slot number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot_start_date_time` DateTime COMMENT 'Start date and time of the wall clock slot when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch` UInt32 COMMENT 'Epoch number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch_start_date_time` DateTime COMMENT 'Start date and time of the wall clock epoch when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `peer_id_unique_key` Int64 COMMENT 'Unique key associated with the identifier of the peer that sent the message',
    `message_id` String COMMENT 'Identifier of the message' CODEC(ZSTD(1)),
    `message_size` UInt32 COMMENT 'Size of the message in bytes' CODEC(ZSTD(1)),
    `topic_layer` LowCardinality(String) COMMENT 'Layer of the topic in the gossipsub protocol',
    `topic_fork_digest_value` LowCardinality(String) COMMENT 'Fork digest value of the topic',
    `topic_name` LowCardinality(String) COMMENT 'Name of the topic',
    `topic_encoding` LowCardinality(String) COMMENT 'Encoding used for the topic',
    `signed_header_1_message_slot` UInt32 COMMENT 'The slot number from the first signed header in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `signed_header_1_message_proposer_index` UInt32 COMMENT 'The proposer index from the first signed header in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `signed_header_1_message_body_root` FixedString(66) COMMENT 'The body root from the first signed header in the slashing' CODEC(ZSTD(1)),
    `signed_header_1_message_parent_root` FixedString(66) COMMENT 'The parent root from the first signed header in the slashing' CODEC(ZSTD(1)),
    `signed_header_1_message_state_root` FixedString(66) COMMENT 'The state root from the first signed header in the slashing' CODEC(ZSTD(1)),
    `signed_header_1_signature` String COMMENT 'The signature for the first signed header in the slashing' CODEC(ZSTD(1)),
    `signed_header_2_message_slot` UInt32 COMMENT 'The slot number from the second signed header in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `signed_header_2_message_proposer_index` UInt32 COMMENT 'The proposer index from the second signed header in the slashing' CODEC(DoubleDelta, ZSTD(1)),
    `signed_header_2_message_body_root` FixedString(66) COMMENT 'The body root from the second signed header in the slashing' CODEC(ZSTD(1)),
    `signed_header_2_message_parent_root` FixedString(66) COMMENT 'The parent root from the second signed header in the slashing' CODEC(ZSTD(1)),
    `signed_header_2_message_state_root` FixedString(66) COMMENT 'The state root from the second signed header in the slashing' CODEC(ZSTD(1)),
    `signed_header_2_signature` String COMMENT 'The signature for the second signed header in the slashing' CODEC(ZSTD(1)),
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
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(wallclock_slot_start_date_time))
ORDER BY (meta_network_name, wallclock_slot_start_date_time, meta_client_name, peer_id_unique_key, message_id)
COMMENT 'Proposer slashings received on the proposer_slashing gossipsub topic, before gossip validation.';

CREATE TABLE IF NOT EXISTS libp2p_gossipsub_proposer_slashing ON CLUSTER '{cluster}'
AS libp2p_gossipsub_proposer_slashing_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'libp2p_gossipsub_proposer_slashing_local', cityHash64(wallclock_slot_start_date_time, meta_network_name, meta_client_name, peer_id_unique_key, message_id))
COMMENT 'Proposer slashings received on the proposer_slashing gossipsub topic, before gossip validation.';

CREATE TABLE IF NOT EXISTS libp2p_gossipsub_voluntary_exit_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(3) COMMENT 'When the client received the message, with millisecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot` UInt32 COMMENT 'Slot number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot_start_date_time` DateTime COMMENT 'Start date and time of the wall clock slot when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch` UInt32 COMMENT 'Epoch number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch_start_date_time` DateTime COMMENT 'Start date and time of the wall clock epoch when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `peer_id_unique_key` Int64 COMMENT 'Unique key associated with the identifier of the peer that sent the message',
    `message_id` String COMMENT 'Identifier of the message' CODEC(ZSTD(1)),
    `message_size` UInt32 COMMENT 'Size of the message in bytes' CODEC(ZSTD(1)),
    `topic_layer` LowCardinality(String) COMMENT 'Layer of the topic in the gossipsub protocol',
    `topic_fork_digest_value` LowCardinality(String) COMMENT 'Fork digest value of the topic',
    `topic_name` LowCardinality(String) COMMENT 'Name of the topic',
    `topic_encoding` LowCardinality(String) COMMENT 'Encoding used for the topic',
    `voluntary_exit_message_epoch` UInt32 COMMENT 'The epoch number from the exit message' CODEC(DoubleDelta, ZSTD(1)),
    `voluntary_exit_message_validator_index` UInt32 COMMENT 'The validator index from the exit message' CODEC(ZSTD(1)),
    `voluntary_exit_signature` String COMMENT 'The signature of the exit message' CODEC(ZSTD(1)),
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
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(wallclock_slot_start_date_time))
ORDER BY (meta_network_name, wallclock_slot_start_date_time, meta_client_name, peer_id_unique_key, message_id)
COMMENT 'Signed voluntary exits received on the voluntary_exit gossipsub topic, before gossip validation.';

CREATE TABLE IF NOT EXISTS libp2p_gossipsub_voluntary_exit ON CLUSTER '{cluster}'
AS libp2p_gossipsub_voluntary_exit_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'libp2p_gossipsub_voluntary_exit_local', cityHash64(wallclock_slot_start_date_time, meta_network_name, meta_client_name, peer_id_unique_key, message_id))
COMMENT 'Signed voluntary exits received on the voluntary_exit gossipsub topic, before gossip validation.';

CREATE TABLE IF NOT EXISTS libp2p_gossipsub_bls_to_execution_change_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `event_date_time` DateTime64(3) COMMENT 'When the client received the message, with millisecond precision' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot` UInt32 COMMENT 'Slot number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_slot_start_date_time` DateTime COMMENT 'Start date and time of the wall clock slot when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch` UInt32 COMMENT 'Epoch number of the wall clock when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `wallclock_epoch_start_date_time` DateTime COMMENT 'Start date and time of the wall clock epoch when the message was received' CODEC(DoubleDelta, ZSTD(1)),
    `peer_id_unique_key` Int64 COMMENT 'Unique key associated with the identifier of the peer that sent the message',
    `message_id` String COMMENT 'Identifier of the message' CODEC(ZSTD(1)),
    `message_size` UInt32 COMMENT 'Size of the message in bytes' CODEC(ZSTD(1)),
    `topic_layer` LowCardinality(String) COMMENT 'Layer of the topic in the gossipsub protocol',
    `topic_fork_digest_value` LowCardinality(String) COMMENT 'Fork digest value of the topic',
    `topic_name` LowCardinality(String) COMMENT 'Name of the topic',
    `topic_encoding` LowCardinality(String) COMMENT 'Encoding used for the topic',
    `exchanging_message_validator_index` UInt32 COMMENT 'The validator index from the exchanging message' CODEC(ZSTD(1)),
    `exchanging_message_from_bls_pubkey` String COMMENT 'The BLS public key from the exchanging message' CODEC(ZSTD(1)),
    `exchanging_message_to_execution_address` FixedString(42) COMMENT 'The execution address from the exchanging message' CODEC(ZSTD(1)),
    `exchanging_signature` String COMMENT 'The signature for the exchanging message' CODEC(ZSTD(1)),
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
    `meta_client_clock_drift` Nullable(Int64) COMMENT 'Signed NTP clock offset in milliseconds that the client added to its local clock for the event timestamps (corrected = local + offset), NULL when the client did not report it' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(wallclock_slot_start_date_time))
ORDER BY (meta_network_name, wallclock_slot_start_date_time, meta_client_name, peer_id_unique_key, message_id)
COMMENT 'Signed BLS to execution changes received on the bls_to_execution_change gossipsub topic, before gossip validation.';

CREATE TABLE IF NOT EXISTS libp2p_gossipsub_bls_to_execution_change ON CLUSTER '{cluster}'
AS libp2p_gossipsub_bls_to_execution_change_local
ENGINE = Distributed('{cluster}', currentDatabase(), 'libp2p_gossipsub_bls_to_execution_change_local', cityHash64(wallclock_slot_start_date_time, meta_network_name, meta_client_name, peer_id_unique_key, message_id))
COMMENT 'Signed BLS to execution changes received on the bls_to_execution_change gossipsub topic, before gossip validation.';
