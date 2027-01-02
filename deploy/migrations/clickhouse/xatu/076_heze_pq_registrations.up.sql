-- Cannon: the sweep threshold of Heze (EIP-8483) validator PQ registration
-- requests, and the registrations in the beacon state.
ALTER TABLE canonical_beacon_block_execution_request_validator_pq_registration_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS sweep_threshold Nullable(UInt16)
        COMMENT 'The sweep threshold the validator asks for' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_block_execution_request_validator_pq_registration ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS sweep_threshold Nullable(UInt16)
        COMMENT 'The sweep threshold the validator asks for' CODEC(ZSTD(1));

-- pq_registration
CREATE TABLE IF NOT EXISTS canonical_beacon_state_pq_registration_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch at whose first slot the change was first seen' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `state_id` LowCardinality(String) COMMENT 'The state ID the registrations were read from, the first slot of the epoch',
    `kind` LowCardinality(String) COMMENT 'validator (BeaconState.validator_pq_registrations) or builder (BeaconState.builder_pq_registrations)',
    `change` LowCardinality(String) COMMENT 'added for the first registration of a validator or builder, updated for one that replaces another, removed for one no longer in the state',
    `position` UInt32 COMMENT 'The index of the registration in its list, in the previous state for removed and in the current state otherwise' CODEC(ZSTD(1)),
    `validator_index` Nullable(UInt32) COMMENT 'The index of the registered validator, NULL for builders' CODEC(ZSTD(1)),
    `builder_pubkey` Nullable(String) COMMENT 'The BLS public key of the registered builder, NULL for validators' CODEC(ZSTD(1)),
    `pq_data` String COMMENT 'The registered PQ material' CODEC(ZSTD(1)),
    `target_index` Nullable(UInt64) COMMENT 'The index of the target validator of the registration, NULL for builders' CODEC(ZSTD(1)),
    `sweep_threshold` Nullable(UInt16) COMMENT 'The registered sweep threshold, NULL for builders' CODEC(ZSTD(1)),
    `registration_slot` UInt32 COMMENT 'The slot the beacon state records for the registration' CODEC(DoubleDelta, ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(epoch_start_date_time))
ORDER BY (meta_network_name, epoch_start_date_time, epoch, kind, change, position)
COMMENT 'Contains the changes to the PQ registrations (EIP-8483) in the Heze beacon state between the starts of consecutive epochs: the registrations the chain accepted, where the execution request tables hold every request.';

CREATE TABLE IF NOT EXISTS canonical_beacon_state_pq_registration ON CLUSTER '{cluster}'
AS canonical_beacon_state_pq_registration_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_state_pq_registration_local, cityHash64(epoch_start_date_time, meta_network_name, epoch, kind, change, position))
COMMENT 'Contains the changes to the PQ registrations (EIP-8483) in the Heze beacon state between the starts of consecutive epochs: the registrations the chain accepted, where the execution request tables hold every request.';
