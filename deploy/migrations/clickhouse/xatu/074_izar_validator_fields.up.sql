-- Cannon: the validator fields Izar adds beside the XMSS key and VRF root.
-- New columns are appended (no AFTER) so the generated pkg/proto/clickhouse
-- field numbers of existing columns stay stable.
ALTER TABLE canonical_beacon_validators_pq_keys_local ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS execution_address Nullable(String)
        COMMENT 'The execution address the validator withdraws to, which replaces its withdrawal credentials' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS max_effective_balance Nullable(UInt64)
        COMMENT 'The highest effective balance the validator can have, in gwei. Its balance above this is swept to the execution address' CODEC(ZSTD(1));

ALTER TABLE canonical_beacon_validators_pq_keys ON CLUSTER '{cluster}'
    ADD COLUMN IF NOT EXISTS execution_address Nullable(String)
        COMMENT 'The execution address the validator withdraws to, which replaces its withdrawal credentials' CODEC(ZSTD(1)),
    ADD COLUMN IF NOT EXISTS max_effective_balance Nullable(UInt64)
        COMMENT 'The highest effective balance the validator can have, in gwei. Its balance above this is swept to the execution address' CODEC(ZSTD(1));
