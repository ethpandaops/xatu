ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS size,
    DROP COLUMN IF EXISTS withdrawals_root,
    DROP COLUMN IF EXISTS mix_hash,
    DROP COLUMN IF EXISTS logs_bloom,
    DROP COLUMN IF EXISTS receipts_root,
    DROP COLUMN IF EXISTS transactions_root;

ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS size,
    DROP COLUMN IF EXISTS withdrawals_root,
    DROP COLUMN IF EXISTS mix_hash,
    DROP COLUMN IF EXISTS logs_bloom,
    DROP COLUMN IF EXISTS receipts_root,
    DROP COLUMN IF EXISTS transactions_root;
