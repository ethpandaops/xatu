-- Cannon: PQ (EIP-8530) validator XMSS public keys and VRF roots, and the VRF
-- proof that is the RANDAO reveal of PQ beacon blocks.

-- validators_pq_keys
CREATE TABLE IF NOT EXISTS canonical_beacon_validators_pq_keys_local ON CLUSTER '{cluster}'
(
    `updated_date_time` DateTime COMMENT 'When this row was last updated' CODEC(DoubleDelta, ZSTD(1)),
    `epoch` UInt32 COMMENT 'The epoch at whose first slot the key was read' CODEC(DoubleDelta, ZSTD(1)),
    `epoch_start_date_time` DateTime COMMENT 'The wall clock time when the epoch started' CODEC(DoubleDelta, ZSTD(1)),
    `index` UInt32 COMMENT 'The index of the validator' CODEC(ZSTD(1)),
    `xmss_pubkey` String COMMENT 'The 40-byte XMSS public key of the validator (canonical_beacon_validators_pubkeys holds the 48-byte form the beacon API serves: eight zero bytes and this key)' CODEC(ZSTD(1)),
    `vrf_root` String COMMENT 'The 40-byte root of the validator VRF tree, which its RANDAO reveals are proofs against' CODEC(ZSTD(1)),
    `meta_network_name` LowCardinality(String) COMMENT 'Ethereum network name'
)
ENGINE = ReplicatedReplacingMergeTree('/clickhouse/{installation}/{cluster}/tables/{shard}/{database}/{table}', '{replica}', updated_date_time)
PARTITION BY meta_network_name
ORDER BY (meta_network_name, index, xmss_pubkey, vrf_root)
COMMENT 'Contains the XMSS public key and VRF root of each PQ validator, written in the first epoch the validator or a change to them is seen.';

CREATE TABLE IF NOT EXISTS canonical_beacon_validators_pq_keys ON CLUSTER '{cluster}'
AS canonical_beacon_validators_pq_keys_local
ENGINE = Distributed('{cluster}', currentDatabase(), canonical_beacon_validators_pq_keys_local, cityHash64(index, meta_network_name))
COMMENT 'Contains the XMSS public key and VRF root of each PQ validator, written in the first epoch the validator or a change to them is seen.';

-- canonical_beacon_block: new columns are appended (no AFTER) so the
-- generated pkg/proto/clickhouse field numbers of existing columns stay stable.
ALTER TABLE canonical_beacon_block_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS randao_reveal_size Nullable(UInt32)
        COMMENT 'The size in bytes of the RANDAO reveal: a 96-byte BLS signature, or from PQ the VRF proof' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS vrf_value Nullable(String)
        COMMENT 'The 40-byte secret the PQ VRF proof reveals (randao_reveal[0]), which the RANDAO mix takes in. Null before PQ' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS randao_mix Nullable(FixedString(66))
        COMMENT 'The RANDAO mix after this block reveal, sha256(bid prev_randao, vrf_value, DOMAIN_RANDAO). Null before PQ' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_block ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS randao_reveal_size Nullable(UInt32)
        COMMENT 'The size in bytes of the RANDAO reveal: a 96-byte BLS signature, or from PQ the VRF proof' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS vrf_value Nullable(String)
        COMMENT 'The 40-byte secret the PQ VRF proof reveals (randao_reveal[0]), which the RANDAO mix takes in. Null before PQ' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS randao_mix Nullable(FixedString(66))
        COMMENT 'The RANDAO mix after this block reveal, sha256(bid prev_randao, vrf_value, DOMAIN_RANDAO). Null before PQ' CODEC(ZSTD(1));
