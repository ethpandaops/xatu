-- Reverse of 045. Dropping the two added columns loses the distinction between
-- a transaction with no fee cap and one that caps at zero, which is what the
-- table could express before them.
ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS max_fee_per_gas_value,
    DROP COLUMN IF EXISTS max_priority_fee_per_gas_value;

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS max_fee_per_gas_value,
    DROP COLUMN IF EXISTS max_priority_fee_per_gas_value;
