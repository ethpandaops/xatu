-- Cannon: PQ (EIP-8205) validator and builder preregistration table.

-- preregistration
CREATE TABLE IF NOT EXISTS canonical_beacon_state_preregistration_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch at whose first slot the change was first seen' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `state_id` LowCardinality(String) COMMENT 'The state ID the preregistrations were read from, the first slot of the epoch',
    `previous_state_id` LowCardinality(String) COMMENT 'The state ID they were compared with, the first slot of the previous epoch, empty when there is no previous PQ state',
    `kind` LowCardinality(String) COMMENT 'validator (BeaconState.validator_preregistrations) or builder (BeaconState.builder_preregistrations)',
    `change` LowCardinality(String) COMMENT 'added for a new preregistration, expired for one removed at or after its expiry epoch, consumed for one removed before it (by a matching deposit)',
    `position` UInt32 COMMENT 'The index of the preregistration in its list, in the current state for added and in the previous state otherwise' CODEC(ZSTD(1)),
    `pubkey` String COMMENT 'The 40-byte XMSS public key' CODEC(ZSTD(1)),
    `withdrawal_credentials` FixedString(66) COMMENT 'The preregistered withdrawal credentials' CODEC(ZSTD(1)),
    `vrf_root` Nullable(String) COMMENT 'The preregistered 40-byte VRF root, NULL for builders' CODEC(ZSTD(1)),
    `expiry_epoch` UInt64 COMMENT 'The epoch at which the preregistration expires' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(epoch_start_date_time))
ORDER BY (meta_network_name, epoch_start_date_time, epoch, kind, change, pubkey)
COMMENT 'Contains the changes to the PQ validator and builder preregistrations between the states at the start of consecutive epochs: summing added minus expired and consumed rows up to an epoch gives the preregistrations at its start.';

CREATE TABLE IF NOT EXISTS canonical_beacon_state_preregistration ON CLUSTER '{cluster}'
AS canonical_beacon_state_preregistration_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_state_preregistration_local, cityHash64(epoch_start_date_time, meta_network_name, epoch, kind, change, pubkey))
COMMENT 'Contains the changes to the PQ validator and builder preregistrations between the states at the start of consecutive epochs: summing added minus expired and consumed rows up to an epoch gives the preregistrations at its start.';
