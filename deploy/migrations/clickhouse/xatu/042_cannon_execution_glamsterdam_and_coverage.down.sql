-- Reverse of 042, in reverse order: the gas split first, then receipts and
-- withdrawals, the fee cap columns, the block header columns, code diffs and
-- the block access list tables last.

------------------------------------------------------------------------
-- The EIP-8037 execution and state gas split, which no receipt or block field
-- carries, and the comments the fork changes the meaning of.
------------------------------------------------------------------------

DROP TABLE IF EXISTS canonical_execution_transaction_gas ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_transaction_gas_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The block gas used';
ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The block gas used';

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The transaction gas used';
ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    COMMENT COLUMN `gas_used` 'The transaction gas used';

ALTER TABLE canonical_execution_erc20_transfers_local ON CLUSTER '{cluster}'
    MODIFY COMMENT 'Contains canonical execution ERC20 transfers data.';
ALTER TABLE canonical_execution_erc20_transfers ON CLUSTER '{cluster}'
    MODIFY COMMENT 'Contains canonical execution ERC20 transfers data.';

------------------------------------------------------------------------
-- Receipts and withdrawals as their own tables, and the rest of what a typed
-- transaction signs on canonical_execution_transaction.
------------------------------------------------------------------------

DROP TABLE IF EXISTS canonical_execution_withdrawal ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_receipt ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_withdrawal_local ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_receipt_local ON CLUSTER '{cluster}' SYNC;

ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS access_list_storage_keys,
    DROP COLUMN IF EXISTS access_list_storage_key_counts,
    DROP COLUMN IF EXISTS access_list_addresses,
    DROP COLUMN IF EXISTS n_access_list_addresses,
    DROP COLUMN IF EXISTS authorization_authorities,
    DROP COLUMN IF EXISTS authorization_nonces,
    DROP COLUMN IF EXISTS authorization_addresses,
    DROP COLUMN IF EXISTS authorization_chain_ids,
    DROP COLUMN IF EXISTS blob_versioned_hashes,
    DROP COLUMN IF EXISTS max_fee_per_blob_gas;

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS access_list_storage_keys,
    DROP COLUMN IF EXISTS access_list_storage_key_counts,
    DROP COLUMN IF EXISTS access_list_addresses,
    DROP COLUMN IF EXISTS n_access_list_addresses,
    DROP COLUMN IF EXISTS authorization_authorities,
    DROP COLUMN IF EXISTS authorization_nonces,
    DROP COLUMN IF EXISTS authorization_addresses,
    DROP COLUMN IF EXISTS authorization_chain_ids,
    DROP COLUMN IF EXISTS blob_versioned_hashes,
    DROP COLUMN IF EXISTS max_fee_per_blob_gas;

------------------------------------------------------------------------
-- The two fee caps as values that can be absent, beside the UInt64 columns
-- that cannot say whether a zero is a cap or no cap.
------------------------------------------------------------------------

-- Dropping the two added columns loses the distinction between
-- a transaction with no fee cap and one that caps at zero, which is what the
-- table could express before them.
ALTER TABLE canonical_execution_transaction ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS max_fee_per_gas_value,
    DROP COLUMN IF EXISTS max_priority_fee_per_gas_value;

ALTER TABLE canonical_execution_transaction_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS max_fee_per_gas_value,
    DROP COLUMN IF EXISTS max_priority_fee_per_gas_value;

------------------------------------------------------------------------
-- The rest of the block header on canonical_execution_block.
------------------------------------------------------------------------

ALTER TABLE canonical_execution_block ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS difficulty,
    DROP COLUMN IF EXISTS size,
    DROP COLUMN IF EXISTS withdrawals_root,
    DROP COLUMN IF EXISTS nonce,
    DROP COLUMN IF EXISTS mix_hash,
    DROP COLUMN IF EXISTS logs_bloom,
    DROP COLUMN IF EXISTS receipts_root,
    DROP COLUMN IF EXISTS transactions_root,
    DROP COLUMN IF EXISTS uncles_hash;

ALTER TABLE canonical_execution_block_local ON CLUSTER '{cluster}'
    DROP COLUMN IF EXISTS difficulty,
    DROP COLUMN IF EXISTS size,
    DROP COLUMN IF EXISTS withdrawals_root,
    DROP COLUMN IF EXISTS nonce,
    DROP COLUMN IF EXISTS mix_hash,
    DROP COLUMN IF EXISTS logs_bloom,
    DROP COLUMN IF EXISTS receipts_root,
    DROP COLUMN IF EXISTS transactions_root,
    DROP COLUMN IF EXISTS uncles_hash;

------------------------------------------------------------------------
-- Code diffs: the fourth state diff, and the only execution-layer trace of an
-- EIP-7702 delegation.
------------------------------------------------------------------------

DROP TABLE IF EXISTS canonical_execution_code_diffs ON CLUSTER '{cluster}' SYNC;
DROP TABLE IF EXISTS canonical_execution_code_diffs_local ON CLUSTER '{cluster}' SYNC;

------------------------------------------------------------------------
-- EIP-7928 block access lists (Glamsterdam): six tables, one per kind of
-- change the list records, all answered by one eth_getBlockAccessList per
-- block.
------------------------------------------------------------------------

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
