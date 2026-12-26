ALTER TABLE canonical_beacon_validators_pq_keys ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS execution_address,
    DROP COLUMN IF EXISTS max_effective_balance;

ALTER TABLE canonical_beacon_validators_pq_keys_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS execution_address,
    DROP COLUMN IF EXISTS max_effective_balance;
