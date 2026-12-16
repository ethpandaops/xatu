-- Cannon: PQ (EIP-8205, EIP-8531) execution request tables.

-- voluntary_exit
CREATE TABLE IF NOT EXISTS canonical_beacon_block_execution_request_voluntary_exit_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `slot` UInt32 COMMENT 'The slot number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `slot_start_date_time` DateTime COMMENT 'The wall clock time when the slot started' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `block_root` FixedString(66) COMMENT 'The root hash of the beacon block' CODEC(ZSTD(1)),
    `block_version` LowCardinality(String) COMMENT 'The version of the beacon block',
    `block_number` UInt64 COMMENT 'The execution block number from the execution payload' CODEC(DoubleDelta, ZSTD(1)),
    `block_hash` FixedString(66) COMMENT 'The execution block hash from the execution payload' CODEC(ZSTD(1)),
    `position_in_block` UInt32 COMMENT 'The index of the request within the payload voluntary exit requests' CODEC(DoubleDelta, ZSTD(1)),
    `pubkey` String COMMENT 'The 40-byte XMSS public key of the validator asking to exit' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(slot_start_date_time))
ORDER BY (meta_network_name, slot_start_date_time, block_root, position_in_block)
COMMENT 'Contains an EIP-8531 execution request voluntary exit from the execution payload of a beacon block.';

CREATE TABLE IF NOT EXISTS canonical_beacon_block_execution_request_voluntary_exit ON CLUSTER '{cluster}'
AS canonical_beacon_block_execution_request_voluntary_exit_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_block_execution_request_voluntary_exit_local, cityHash64(slot_start_date_time, meta_network_name, block_root, position_in_block))
COMMENT 'Contains an EIP-8531 execution request voluntary exit from the execution payload of a beacon block.';

-- validator_preregistration
CREATE TABLE IF NOT EXISTS canonical_beacon_block_execution_request_validator_preregistration_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `slot` UInt32 COMMENT 'The slot number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `slot_start_date_time` DateTime COMMENT 'The wall clock time when the slot started' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `block_root` FixedString(66) COMMENT 'The root hash of the beacon block' CODEC(ZSTD(1)),
    `block_version` LowCardinality(String) COMMENT 'The version of the beacon block',
    `block_number` UInt64 COMMENT 'The execution block number from the execution payload' CODEC(DoubleDelta, ZSTD(1)),
    `block_hash` FixedString(66) COMMENT 'The execution block hash from the execution payload' CODEC(ZSTD(1)),
    `position_in_block` UInt32 COMMENT 'The index of the request within the payload validator preregistration requests' CODEC(DoubleDelta, ZSTD(1)),
    `pubkey` String COMMENT 'The 40-byte XMSS public key being preregistered' CODEC(ZSTD(1)),
    `withdrawal_credentials` FixedString(66) COMMENT 'The withdrawal credentials bound to the key' CODEC(ZSTD(1)),
    `vrf_root` String COMMENT 'The 40-byte VRF root bound to the key' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(slot_start_date_time))
ORDER BY (meta_network_name, slot_start_date_time, block_root, position_in_block)
COMMENT 'Contains an EIP-8205 execution request validator preregistration from the execution payload of a beacon block.';

CREATE TABLE IF NOT EXISTS canonical_beacon_block_execution_request_validator_preregistration ON CLUSTER '{cluster}'
AS canonical_beacon_block_execution_request_validator_preregistration_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_block_execution_request_validator_preregistration_local, cityHash64(slot_start_date_time, meta_network_name, block_root, position_in_block))
COMMENT 'Contains an EIP-8205 execution request validator preregistration from the execution payload of a beacon block.';

-- builder_preregistration
CREATE TABLE IF NOT EXISTS canonical_beacon_block_execution_request_builder_preregistration_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `slot` UInt32 COMMENT 'The slot number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `slot_start_date_time` DateTime COMMENT 'The wall clock time when the slot started' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `block_root` FixedString(66) COMMENT 'The root hash of the beacon block' CODEC(ZSTD(1)),
    `block_version` LowCardinality(String) COMMENT 'The version of the beacon block',
    `block_number` UInt64 COMMENT 'The execution block number from the execution payload' CODEC(DoubleDelta, ZSTD(1)),
    `block_hash` FixedString(66) COMMENT 'The execution block hash from the execution payload' CODEC(ZSTD(1)),
    `position_in_block` UInt32 COMMENT 'The index of the request within the payload builder preregistration requests' CODEC(DoubleDelta, ZSTD(1)),
    `pubkey` String COMMENT 'The 40-byte XMSS public key being preregistered' CODEC(ZSTD(1)),
    `withdrawal_credentials` FixedString(66) COMMENT 'The withdrawal credentials bound to the key' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(slot_start_date_time))
ORDER BY (meta_network_name, slot_start_date_time, block_root, position_in_block)
COMMENT 'Contains an EIP-8205 execution request builder preregistration from the execution payload of a beacon block.';

CREATE TABLE IF NOT EXISTS canonical_beacon_block_execution_request_builder_preregistration ON CLUSTER '{cluster}'
AS canonical_beacon_block_execution_request_builder_preregistration_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_block_execution_request_builder_preregistration_local, cityHash64(slot_start_date_time, meta_network_name, block_root, position_in_block))
COMMENT 'Contains an EIP-8205 execution request builder preregistration from the execution payload of a beacon block.';
