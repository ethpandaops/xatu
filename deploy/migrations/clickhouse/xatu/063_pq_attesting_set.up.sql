-- Cannon: Orbit (EIP-8558) attesting set tables.

-- attesting_set
CREATE TABLE IF NOT EXISTS canonical_beacon_state_attesting_set_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch the attesting set attests at' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `state_id` LowCardinality(String) COMMENT 'The state ID the attesting set was read from, the first slot of the epoch',
    `core_size` UInt32 COMMENT 'The number of validators in the core' CODEC(ZSTD(1)),
    `orbit_size` UInt32 COMMENT 'The number of validators in the orbit' CODEC(ZSTD(1)),
    `orbit_candidate_count` UInt32 COMMENT 'The number of candidates the orbit was drawn from (orbit_candidate_count)' CODEC(ZSTD(1)),
    `core_entry_balance` UInt64 COMMENT 'BeaconState.core_entry_balance in gwei at the first slot of the epoch: the entry budget carried for waiting core entrants after the set of the next epoch was fixed' CODEC(ZSTD(1)),
    `core_effective_balance` UInt64 COMMENT 'The combined effective balance of the core in gwei' CODEC(ZSTD(1)),
    `orbit_effective_balance` UInt64 COMMENT 'The combined effective balance of the orbit in gwei' CODEC(ZSTD(1)),
    `core_entered` UInt32 COMMENT 'The number of core validators that were not in the core of the previous epoch' CODEC(ZSTD(1)),
    `core_left` UInt32 COMMENT 'The number of core validators of the previous epoch that are not in this core' CODEC(ZSTD(1)),
    `orbit_entered` UInt32 COMMENT 'The number of orbit validators that were not in the orbit of the previous epoch' CODEC(ZSTD(1)),
    `orbit_left` UInt32 COMMENT 'The number of orbit validators of the previous epoch that are not in this orbit' CODEC(ZSTD(1)),
    `core_reranked` Bool COMMENT 'Whether the core holds the validators of the previous epoch in another rank order',
    `has_previous` Bool COMMENT 'Whether the state held the attesting set of the previous epoch (when false the changes count against an empty set)',
    `core_listed` Bool COMMENT 'Whether canonical_beacon_state_attesting_set_member lists the core for this epoch, which it does when the core or its rank order differs from the previous epoch',
    `orbit_listed` Bool COMMENT 'Whether canonical_beacon_state_attesting_set_member lists the orbit for this epoch, which it does when the orbit differs from the previous epoch',
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(epoch_start_date_time))
ORDER BY (meta_network_name, epoch_start_date_time, epoch)
COMMENT 'Contains the size, entry budget and changes of the Orbit attesting set (core and orbit) of each epoch, read from BeaconState.attesting_sets.';

CREATE TABLE IF NOT EXISTS canonical_beacon_state_attesting_set ON CLUSTER '{cluster}'
AS canonical_beacon_state_attesting_set_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_state_attesting_set_local, cityHash64(epoch_start_date_time, meta_network_name, epoch))
COMMENT 'Contains the size, entry budget and changes of the Orbit attesting set (core and orbit) of each epoch, read from BeaconState.attesting_sets.';

-- attesting_set_member
CREATE TABLE IF NOT EXISTS canonical_beacon_state_attesting_set_member_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch of the listed attesting set' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `state_id` LowCardinality(String) COMMENT 'The state ID the attesting set was read from, the first slot of the epoch',
    `role` LowCardinality(String) COMMENT 'The role of the validator in the attesting set: core or orbit',
    `validator_index` UInt32 COMMENT 'The index of the validator' CODEC(ZSTD(1)),
    `core_rank` Nullable(UInt32) COMMENT 'The position of a core validator in the core, 0 for the best ranked, NULL for orbit validators' CODEC(ZSTD(1)),
    `effective_balance` UInt64 COMMENT 'The effective balance of the validator in gwei at the first slot of the epoch' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(epoch_start_date_time))
ORDER BY (meta_network_name, epoch_start_date_time, epoch, role, validator_index)
COMMENT 'Contains the validators of the Orbit core and orbit, listed only for epochs where they differ from the previous epoch (see core_listed and orbit_listed in canonical_beacon_state_attesting_set): the set of an epoch is the latest listed core and orbit at or before it.';

CREATE TABLE IF NOT EXISTS canonical_beacon_state_attesting_set_member ON CLUSTER '{cluster}'
AS canonical_beacon_state_attesting_set_member_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_state_attesting_set_member_local, cityHash64(epoch_start_date_time, meta_network_name, epoch, role, validator_index))
COMMENT 'Contains the validators of the Orbit core and orbit, listed only for epochs where they differ from the previous epoch (see core_listed and orbit_listed in canonical_beacon_state_attesting_set): the set of an epoch is the latest listed core and orbit at or before it.';
