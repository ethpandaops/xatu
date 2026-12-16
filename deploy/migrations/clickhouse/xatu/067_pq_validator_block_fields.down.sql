-- Drop cannon PQ (EIP-8530) validator keys and block VRF proof fields.

ALTER TABLE canonical_beacon_block ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS randao_reveal_size,
    DROP COLUMN IF EXISTS vrf_value,
    DROP COLUMN IF EXISTS randao_mix;

ALTER TABLE canonical_beacon_block_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS randao_reveal_size,
    DROP COLUMN IF EXISTS vrf_value,
    DROP COLUMN IF EXISTS randao_mix;

-- validators_pq_keys
DROP TABLE IF EXISTS canonical_beacon_validators_pq_keys ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_beacon_validators_pq_keys_local ON CLUSTER '{cluster}' SYNC;
