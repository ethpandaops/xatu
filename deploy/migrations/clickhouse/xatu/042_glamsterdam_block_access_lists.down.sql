DROP TABLE IF EXISTS canonical_execution_bal_accounts ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_code_changes ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_nonce_changes ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_balance_changes ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_storage_reads ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_storage_changes ON CLUSTER '{cluster}' SYNC;

DROP TABLE IF EXISTS canonical_execution_bal_accounts_local ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_code_changes_local ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_nonce_changes_local ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_balance_changes_local ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_storage_reads_local ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_bal_storage_changes_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS slot_number,
    DROP COLUMN IF EXISTS block_access_list_hash,
    DROP COLUMN IF EXISTS requests_hash,
    DROP COLUMN IF EXISTS parent_beacon_block_root;

ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS slot_number,
    DROP COLUMN IF EXISTS block_access_list_hash,
    DROP COLUMN IF EXISTS requests_hash,
    DROP COLUMN IF EXISTS parent_beacon_block_root;
