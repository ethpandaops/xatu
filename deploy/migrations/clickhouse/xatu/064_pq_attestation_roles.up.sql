-- Cannon: PQ (EIP-8558) attesting set roles and XMSS signature counts of the
-- attestations in beacon blocks.

-- New columns are appended (no AFTER) so the generated pkg/proto/clickhouse
-- field numbers of existing columns stay stable.
ALTER TABLE canonical_beacon_elaborated_attestation_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS validator_roles Array(LowCardinality(String))
        COMMENT 'The attesting set role (core or orbit) of each of validators, in the same order, at the target epoch. Empty before PQ' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS attestation_signature_count Nullable(UInt32)
        COMMENT 'The number of XMSS signatures the whole attestation carries, one per attester of all its committees. Null before PQ' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS attestation_committee_bits Nullable(String)
        COMMENT 'The committee bits of the whole attestation as hex of their SSZ bytes. Null before Electra' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_elaborated_attestation ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS validator_roles Array(LowCardinality(String))
        COMMENT 'The attesting set role (core or orbit) of each of validators, in the same order, at the target epoch. Empty before PQ' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS attestation_signature_count Nullable(UInt32)
        COMMENT 'The number of XMSS signatures the whole attestation carries, one per attester of all its committees. Null before PQ' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS attestation_committee_bits Nullable(String)
        COMMENT 'The committee bits of the whole attestation as hex of their SSZ bytes. Null before Electra' CODEC(ZSTD(1));

-- pq_attestation_summary
CREATE TABLE IF NOT EXISTS canonical_beacon_block_pq_attestation_summary_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `slot` UInt32 COMMENT 'The slot number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `slot_start_date_time` DateTime COMMENT 'The wall clock time when the slot started' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch number from beacon block payload' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `block_root` FixedString(66) COMMENT 'The root hash of the beacon block' CODEC(ZSTD(1)),
    `block_version` LowCardinality(String) COMMENT 'The version of the beacon block',
    `attestation_count` UInt32 COMMENT 'The number of attestations in the block' CODEC(ZSTD(1)),
    `signature_count` UInt32 COMMENT 'The number of XMSS signatures in the attestations of the block' CODEC(ZSTD(1)),
    `core_signature_count` UInt32 COMMENT 'The number of those signatures by validators in the core of their attestation target epoch' CODEC(ZSTD(1)),
    `orbit_signature_count` UInt32 COMMENT 'The number of those signatures by validators in the orbit of their attestation target epoch (get_orbit_attestation_signature_count)' CODEC(ZSTD(1)),
    `attester_slashing_signature_count` UInt32 COMMENT 'The number of XMSS signatures in both indexed attestations of each attester slashing of the block (get_attester_slashing_signature_count)' CODEC(ZSTD(1)),
    `core_inclusion_delay_min` Nullable(UInt32) COMMENT 'The smallest inclusion delay (block slot minus attestation slot) of a core signature, NULL without core signatures' CODEC(ZSTD(1)),
    `core_inclusion_delay_max` Nullable(UInt32) COMMENT 'The largest inclusion delay of a core signature, NULL without core signatures' CODEC(ZSTD(1)),
    `core_inclusion_delay_sum` UInt64 COMMENT 'The sum of the inclusion delays of the core signatures, which divided by core_signature_count gives their mean' CODEC(ZSTD(1)),
    `orbit_inclusion_delay_min` Nullable(UInt32) COMMENT 'The smallest inclusion delay of an orbit signature, NULL without orbit signatures' CODEC(ZSTD(1)),
    `orbit_inclusion_delay_max` Nullable(UInt32) COMMENT 'The largest inclusion delay of an orbit signature, NULL without orbit signatures' CODEC(ZSTD(1)),
    `orbit_inclusion_delay_sum` UInt64 COMMENT 'The sum of the inclusion delays of the orbit signatures, which divided by orbit_signature_count gives their mean' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY (meta_network_name, toYYYYMM(slot_start_date_time))
ORDER BY (meta_network_name, slot_start_date_time, block_root)
COMMENT 'Contains the XMSS signatures carried by the attestations and attester slashings of each PQ beacon block, by the attesting set role of the attester, with the inclusion delay of each role.';

CREATE TABLE IF NOT EXISTS canonical_beacon_block_pq_attestation_summary ON CLUSTER '{cluster}'
AS canonical_beacon_block_pq_attestation_summary_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_block_pq_attestation_summary_local, cityHash64(slot_start_date_time, meta_network_name, block_root))
COMMENT 'Contains the XMSS signatures carried by the attestations and attester slashings of each PQ beacon block, by the attesting set role of the attester, with the inclusion delay of each role.';
